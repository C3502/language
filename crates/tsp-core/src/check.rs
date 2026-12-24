pub use crate::annotations::{
    metadata::{AnnotationSite, EffectiveAnnotation},
    AnnotationRetention, AnnotationTarget,
};
use crate::ast;
use crate::ast_helpers::module_export_name;
use crate::diagnostic::Diagnostic;
use crate::project::{
    build_linked_project_from_asts, build_module_graph_from_rewritten_sources,
    build_module_graph_with_target, normalize_project_path, ProjectModuleGraph, ProjectSource,
};
use crate::target::{CompilationTarget, EvaluationPhase};
use crate::{parse_syntax, resolve, MacroModule, Span};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckPhase {
    Parse,
    Validate,
    Expand,
    Project,
    Resolve,
}

impl CheckPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Parse => "parse",
            Self::Validate => "validate",
            Self::Expand => "expand",
            Self::Project => "project",
            Self::Resolve => "resolve",
        }
    }

    pub fn fallback_code(self) -> &'static str {
        match self {
            Self::Parse => "parse-error",
            Self::Validate => "validation-error",
            Self::Expand => "macro-error",
            Self::Project => "project-error",
            Self::Resolve => "semantic-error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckDiagnostic {
    pub phase: CheckPhase,
    pub diagnostic: Diagnostic,
}

impl CheckDiagnostic {
    pub fn code(&self) -> &str {
        self.diagnostic
            .code
            .as_deref()
            .unwrap_or_else(|| self.phase.fallback_code())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub diagnostics: Vec<CheckDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectCheckDiagnostic {
    pub path: PathBuf,
    pub phase: CheckPhase,
    pub diagnostic: Diagnostic,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectAnalysis {
    pub effective_annotations: Vec<EffectiveAnnotation>,
    pub diagnostics: Vec<ProjectCheckDiagnostic>,
    pub runtime_descriptor_requirements: Vec<resolve::RuntimeDescriptorRequirement>,
}

/// Macro-expanded ASTs for every module of a checked project.
///
/// The check pipeline expands compile-time macros while validating a project.
/// Retaining those ASTs lets a backend emit code from the already-expanded
/// modules instead of parsing the project and executing its macros again.
#[derive(Debug, Clone, Default)]
pub struct ExpandedProject {
    modules: BTreeMap<PathBuf, ast::SourceFile>,
}

impl ExpandedProject {
    pub fn new(modules: impl IntoIterator<Item = (PathBuf, ast::SourceFile)>) -> Self {
        Self {
            modules: modules.into_iter().collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }

    pub fn len(&self) -> usize {
        self.modules.len()
    }

    /// Looks up the expanded AST for `path`.
    ///
    /// Project paths are normalized by the check pipeline, while backends
    /// resolve modules through canonical paths, so equivalent spellings of
    /// the same file are accepted.
    pub fn get(&self, path: &Path) -> Option<&ast::SourceFile> {
        if let Some(source_file) = self.modules.get(path) {
            return Some(source_file);
        }
        let canonical = std::fs::canonicalize(path).ok();
        if let Some(canonical) = canonical.as_deref() {
            if let Some(source_file) = self.modules.get(canonical) {
                return Some(source_file);
            }
        }
        let normalized = normalize_project_path(path);
        if let Some(source_file) = self.modules.get(&normalized) {
            return Some(source_file);
        }
        if let Some(canonical) = canonical.as_deref() {
            let normalized = normalize_project_path(canonical);
            if let Some(source_file) = self.modules.get(&normalized) {
                return Some(source_file);
            }
            if let Some((_, source_file)) = self
                .modules
                .iter()
                .find(|(key, _)| std::fs::canonicalize(key).ok().as_deref() == Some(canonical))
            {
                return Some(source_file);
            }
        }
        None
    }
}

impl CheckResult {
    pub fn is_empty(&self) -> bool {
        self.diagnostics.is_empty()
    }
}

/// Checks a set of in-memory project modules with one shared linked symbol
/// table. Relative imports are resolved from the supplied project paths.
pub fn check_project_sources(sources: &[ProjectSource]) -> Vec<ProjectCheckDiagnostic> {
    check_project_sources_with_target(sources, CompilationTarget::default())
}

pub fn check_project_sources_with_target(
    sources: &[ProjectSource],
    target: CompilationTarget,
) -> Vec<ProjectCheckDiagnostic> {
    analyze_project_sources_with_target(sources, target).diagnostics
}

pub fn analyze_project_sources_with_target(
    sources: &[ProjectSource],
    target: CompilationTarget,
) -> ProjectAnalysis {
    analyze_project_sources_with_target_and_expansion(sources, target, false).0
}

fn analyze_project_sources_with_target_and_expansion(
    sources: &[ProjectSource],
    target: CompilationTarget,
    collect_expansion: bool,
) -> (ProjectAnalysis, ExpandedProject) {
    let (imports, graph) = prepare_project(sources, target);
    analyze_prepared_project(imports, graph, target, None, collect_expansion)
}

pub fn analyze_editor_project<E>(
    sources: &mut Vec<ProjectSource>,
    target: CompilationTarget,
    mut read_source: impl FnMut(&Path) -> Result<Option<String>, E>,
    editor_types: Option<&mut HashMap<PathBuf, resolve::EditorTypes>>,
) -> Result<ProjectAnalysis, E> {
    let mut visited: HashSet<_> = sources
        .iter()
        .map(|source| normalize_project_path(&source.path))
        .collect();
    loop {
        let (imports, graph) = prepare_project(sources, target);
        let previous_len = sources.len();
        for path in graph.dependency_candidates() {
            if visited.insert(path.clone()) {
                if let Some(source) = read_source(&path)? {
                    sources.push(ProjectSource::new(path, source));
                }
            }
        }
        if sources.len() == previous_len {
            return Ok(analyze_prepared_project(imports, graph, target, editor_types, false).0);
        }
    }
}

fn prepare_project(
    sources: &[ProjectSource],
    target: CompilationTarget,
) -> (crate::macro_imports::ImportMacroPass, ProjectModuleGraph) {
    let imports = crate::macro_imports::apply_import_macros(sources, target);
    let graph =
        build_module_graph_from_rewritten_sources(&imports.sources, &imports.source_files, target);
    (imports, graph)
}

fn analyze_prepared_project(
    imports: crate::macro_imports::ImportMacroPass,
    graph: ProjectModuleGraph,
    target: CompilationTarget,
    mut editor_types: Option<&mut HashMap<PathBuf, resolve::EditorTypes>>,
    collect_expansion: bool,
) -> (ProjectAnalysis, ExpandedProject) {
    let crate::macro_imports::ImportMacroPass {
        sources: rewritten_sources,
        source_files,
        diagnostics: import_macro_diagnostics,
    } = imports;
    let resolution_order = project_resolution_order(&graph);
    let global_extensions = graph.global_extensions().to_vec();
    let parse_failures = graph.parse_failures().to_vec();
    let parse_failure_paths = parse_failures
        .iter()
        .map(|failure| normalize_project_path(&failure.path))
        .collect::<HashSet<_>>();
    let rewritten_asts = rewritten_sources
        .iter()
        .zip(&source_files)
        .filter_map(|(source, source_file)| {
            source_file
                .as_ref()
                .map(|source_file| (normalize_project_path(&source.path), source_file))
        })
        .collect::<HashMap<_, _>>();
    let static_dependencies = graph
        .modules()
        .iter()
        .map(|module| {
            (
                module.path.clone(),
                module
                    .static_dependencies
                    .iter()
                    .filter(|dependency| {
                        dependency.kind == crate::project::ModuleDependencyKind::Static
                    })
                    .filter_map(|dependency| match &dependency.target {
                        crate::project::ModuleDependencyTarget::Project(path) => Some(path.clone()),
                        crate::project::ModuleDependencyTarget::StandardLibrary
                        | crate::project::ModuleDependencyTarget::Unresolved => None,
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    let mut diagnostics = import_macro_diagnostics
        .into_iter()
        .map(|(path, diagnostic)| ProjectCheckDiagnostic {
            path,
            phase: CheckPhase::Expand,
            diagnostic,
        })
        .collect::<Vec<_>>();
    diagnostics.extend(
        graph
            .into_diagnostics()
            .into_iter()
            .filter(|diagnostic| !is_compile_time_export_diagnostic(&rewritten_asts, diagnostic))
            .map(|diagnostic| ProjectCheckDiagnostic {
                path: diagnostic.path,
                phase: CheckPhase::Project,
                diagnostic: diagnostic.diagnostic,
            }),
    );
    for failure in parse_failures {
        diagnostics.extend(failure.diagnostics.into_iter().map(|mut diagnostic| {
            if diagnostic.code.is_none() {
                diagnostic.code = Some("parse-error".to_owned());
            }
            ProjectCheckDiagnostic {
                path: failure.path.clone(),
                phase: CheckPhase::Parse,
                diagnostic,
            }
        }));
    }

    let mut parsed = Vec::new();
    for source in &rewritten_sources {
        let path = normalize_project_path(&source.path);
        if parse_failure_paths.contains(&path) {
            continue;
        }
        let source_file = match crate::parse_syntax_for_path(&source.source, &source.path) {
            Ok(source_file) => source_file,
            Err(errors) => {
                diagnostics.extend(errors.into_iter().map(|diagnostic| ProjectCheckDiagnostic {
                    path: path.clone(),
                    phase: CheckPhase::Parse,
                    diagnostic,
                }));
                continue;
            }
        };
        parsed.push((path, source.source.clone(), source_file));
    }

    let raw_linked = build_linked_project_from_asts(
        &parsed
            .iter()
            .map(|(path, _, source_file)| (path.clone(), source_file.clone()))
            .collect::<Vec<_>>(),
    );
    let compile_time_target = CompilationTarget {
        evaluation: EvaluationPhase::CompileTime,
        ..target
    };
    let mut compile_time_asts = Vec::with_capacity(parsed.len());
    let mut unavailable_functions = HashMap::new();
    let mut filtered_modules = Vec::with_capacity(parsed.len());
    for (path, source, source_file) in parsed {
        let import_environment = raw_linked.import_environment(&path, &source_file);
        let semantics = crate::annotations::AnnotationSemantics::from_source(
            &source_file,
            Some(&import_environment),
        );
        let filtered =
            crate::target::filter_source_file_with_semantics(&source_file, target, &semantics);
        let (compile_time_ast, unavailable) = if target == compile_time_target {
            (
                filtered.source_file.clone(),
                filtered.unavailable_functions.clone(),
            )
        } else {
            let compile_time = crate::target::filter_source_file_with_semantics(
                &source_file,
                compile_time_target,
                &semantics,
            );
            if filtered.diagnostics.is_empty() {
                diagnostics.extend(compile_time.diagnostics.into_iter().map(|diagnostic| {
                    ProjectCheckDiagnostic {
                        path: path.clone(),
                        phase: CheckPhase::Validate,
                        diagnostic,
                    }
                }));
            }
            (compile_time.source_file, compile_time.unavailable_functions)
        };
        compile_time_asts.push((path.clone(), compile_time_ast));
        unavailable_functions.insert(path.clone(), unavailable);
        if !filtered.diagnostics.is_empty() {
            diagnostics.extend(filtered.diagnostics.into_iter().map(|diagnostic| {
                ProjectCheckDiagnostic {
                    path: path.clone(),
                    phase: CheckPhase::Validate,
                    diagnostic,
                }
            }));
            continue;
        }
        filtered_modules.push((path, source, filtered, import_environment));
    }
    let compile_time_linked = build_linked_project_from_asts(&compile_time_asts);
    let compile_time = crate::compile_time::Context::new(
        &compile_time_asts,
        compile_time_linked,
        unavailable_functions,
    );

    let mut metadata = crate::annotations::metadata::ModuleAnnotations::default();
    let mut prepared = Vec::new();
    let mut module_expression_strings = HashMap::new();
    for (path, source, filtered, import_environment) in filtered_modules {
        let filtered_semantics = crate::annotations::AnnotationSemantics::from_source(
            &filtered.source_file,
            Some(&import_environment),
        );
        let module_context = compile_time.clone_context().with_current_module(&path);
        let validation = validate_project_with_namespace_merges(
            &filtered.source_file,
            &filtered_semantics,
            module_context.clone_context(),
        );
        if !validation.diagnostics.is_empty() {
            diagnostics.extend(validation.diagnostics.into_iter().map(|diagnostic| {
                ProjectCheckDiagnostic {
                    path: path.clone(),
                    phase: CheckPhase::Validate,
                    diagnostic,
                }
            }));
            continue;
        }
        if target != compile_time_target {
            diagnostics.extend(
                module_context
                    .resolve_constant_operands(
                        target,
                        &global_extensions,
                        &validation.module_expression_strings.computed_imports,
                    )
                    .into_iter()
                    .map(|diagnostic| ProjectCheckDiagnostic {
                        path: path.clone(),
                        phase: CheckPhase::Resolve,
                        diagnostic,
                    }),
            );
        }
        let macro_modules =
            crate::macro_imports::macro_modules_for_project_root(&rewritten_sources, &path);
        let macro_path = (!macro_modules.is_empty()).then_some(path.as_path());
        let expansion = crate::macros::expand_checked_project_module(
            &filtered.source_file,
            &source,
            macro_path,
            &macro_modules,
            target,
        );
        let mut expansion_failures = Vec::new();
        for diagnostic in expansion.diagnostics {
            if diagnostic.severity.is_error() {
                expansion_failures.push(diagnostic);
            } else {
                diagnostics.push(ProjectCheckDiagnostic {
                    path: path.clone(),
                    phase: CheckPhase::Expand,
                    diagnostic,
                });
            }
        }
        if !expansion_failures.is_empty() {
            diagnostics.extend(expansion_failures.into_iter().map(|diagnostic| {
                ProjectCheckDiagnostic {
                    path: path.clone(),
                    phase: CheckPhase::Expand,
                    diagnostic,
                }
            }));
            continue;
        }
        let expanded_semantics = crate::annotations::AnnotationSemantics::from_source(
            &expansion.source_file,
            Some(&import_environment),
        );
        let crate::validation::SourceValidation {
            annotation_metadata,
            diagnostics: validation,
            module_expression_strings: validated_paths,
        } = validate_project_with_namespace_merges(
            &expansion.source_file,
            &expanded_semantics,
            module_context,
        );
        if !validation.is_empty() {
            diagnostics.extend(
                validation
                    .into_iter()
                    .map(|diagnostic| ProjectCheckDiagnostic {
                        path: path.clone(),
                        phase: CheckPhase::Validate,
                        diagnostic,
                    }),
            );
            continue;
        }
        let filtered = crate::target::FilteredSource {
            source_file: expansion.source_file,
            diagnostics: filtered.diagnostics,
            unavailable_functions: filtered.unavailable_functions,
            target: filtered.target,
            removed_spans: filtered.removed_spans,
        };
        module_expression_strings.insert(path.clone(), validated_paths);
        metadata.extend(annotation_metadata);
        prepared.push((path, filtered));
    }

    let mut linked = build_linked_project_from_asts(
        &prepared
            .iter()
            .map(|(path, filtered)| (path.clone(), filtered.source_file.clone()))
            .collect::<Vec<_>>(),
    )
    .with_module_expression_strings(module_expression_strings);
    prepared.sort_by_key(|(path, _)| resolution_order.get(path).copied().unwrap_or(usize::MAX));
    linked.populate_module_initialization_errors(
        &prepared,
        &static_dependencies,
        &global_extensions,
    );
    let mut descriptors = resolve::DescriptorAnalysis::default();
    for (path, filtered) in &prepared {
        let environment = linked.import_environment(path, &filtered.source_file);
        let (module_diagnostics, module_descriptors) =
            resolve::resolve_filtered_with_imports_and_globals(
                filtered,
                Some(environment),
                &global_extensions,
                Some(path),
                None,
                editor_types
                    .as_deref_mut()
                    .and_then(|files| files.get_mut(path)),
            );
        descriptors.extend(module_descriptors);
        diagnostics.extend(module_diagnostics.into_iter().map(|diagnostic| {
            ProjectCheckDiagnostic {
                path: path.clone(),
                phase: CheckPhase::Resolve,
                diagnostic,
            }
        }));
    }
    let (runtime_descriptor_requirements, descriptor_diagnostics) = descriptors.finish();
    diagnostics.extend(
        descriptor_diagnostics
            .into_iter()
            .map(|(path, diagnostic)| ProjectCheckDiagnostic {
                path: path.expect("project descriptor uses have a module path"),
                phase: CheckPhase::Resolve,
                diagnostic,
            }),
    );
    let expanded = if collect_expansion {
        ExpandedProject::new(
            prepared
                .iter()
                .map(|(path, filtered)| (path.clone(), filtered.source_file.clone())),
        )
    } else {
        ExpandedProject::default()
    };
    (
        ProjectAnalysis {
            effective_annotations: metadata.effective(),
            diagnostics,
            runtime_descriptor_requirements,
        },
        expanded,
    )
}

fn project_resolution_order(graph: &ProjectModuleGraph) -> HashMap<PathBuf, usize> {
    fn visit(
        graph: &ProjectModuleGraph,
        path: &Path,
        visiting: &mut std::collections::HashSet<PathBuf>,
        visited: &mut std::collections::HashSet<PathBuf>,
        order: &mut Vec<PathBuf>,
    ) {
        if visited.contains(path) || !visiting.insert(path.to_path_buf()) {
            return;
        }
        if let Some(module) = graph.module(path) {
            for dependency in module.static_dependency_paths() {
                visit(graph, dependency, visiting, visited, order);
            }
        }
        visiting.remove(path);
        if visited.insert(path.to_path_buf()) {
            order.push(path.to_path_buf());
        }
    }

    let mut visiting = std::collections::HashSet::new();
    let mut visited = std::collections::HashSet::new();
    let mut order = Vec::new();
    for module in graph.modules() {
        visit(graph, &module.path, &mut visiting, &mut visited, &mut order);
    }
    order
        .into_iter()
        .enumerate()
        .map(|(index, path)| (path, index))
        .collect()
}

pub fn check(source: &str) -> CheckResult {
    check_source_text(source, CompilationTarget::default(), &[])
}

/// Checks an in-memory source file with explicit compile-time module sources.
pub fn check_with_modules(source: &str, modules: &[MacroModule]) -> CheckResult {
    check_source_text(source, CompilationTarget::default(), modules)
}

pub fn check_with_modules_and_target(
    source: &str,
    modules: &[MacroModule],
    target: CompilationTarget,
) -> CheckResult {
    check_source_text(source, target, modules)
}

/// Checks a file-backed project entry and its relative dependencies.
pub fn check_project(root: impl AsRef<Path>, entry: impl AsRef<Path>) -> CheckResult {
    check_project_with_target(root, entry, CompilationTarget::default())
}

pub fn check_project_with_target(
    root: impl AsRef<Path>,
    entry: impl AsRef<Path>,
    target: CompilationTarget,
) -> CheckResult {
    let path = project_entry_path(root.as_ref(), entry.as_ref());
    let (files, load_errors) = check_project_files_with_target(&[path], target);
    if let Some(diagnostic) = load_errors.into_iter().next() {
        return CheckResult {
            diagnostics: vec![CheckDiagnostic {
                phase: CheckPhase::Validate,
                diagnostic,
            }],
        };
    }
    CheckResult {
        diagnostics: files
            .into_iter()
            .flat_map(|file| file.diagnostics)
            .collect(),
    }
}

pub struct CheckedProjectFile {
    pub path: PathBuf,
    pub source: String,
    pub diagnostics: Vec<CheckDiagnostic>,
}

struct LoadedProjectSources {
    sources: Vec<ProjectSource>,
    load_errors: Vec<Diagnostic>,
    entry_paths: HashMap<PathBuf, PathBuf>,
}

fn load_project_sources(entries: &[PathBuf], target: CompilationTarget) -> LoadedProjectSources {
    let mut sources = Vec::new();
    let mut load_errors = Vec::new();
    let mut entry_paths = HashMap::new();
    let mut visited = HashSet::new();
    let mut pending = Vec::new();
    for entry in entries {
        // Resolve directory aliases while keeping the source filename (and
        // hence its declaration-file suffix) as specified by the caller.
        let identity =
            std::path::absolute(entry).and_then(|path| match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) => Ok(parent.canonicalize()?.join(name)),
                _ => Ok(path),
            });
        match identity {
            Ok(identity) => {
                if visited.insert(identity.clone()) {
                    entry_paths.insert(identity.clone(), entry.to_path_buf());
                    pending.push(identity);
                }
            }
            Err(error) => load_errors.push(project_load_error(entry, error)),
        }
    }

    while !pending.is_empty() {
        for path in pending.drain(..) {
            match std::fs::read_to_string(&path) {
                Ok(source) => sources.push(ProjectSource::new(path, source)),
                Err(error) => load_errors.push(project_load_error(&path, error)),
            }
        }
        let graph = build_module_graph_with_target(&sources, target);
        for module in graph.modules() {
            for dependency in module
                .static_dependencies
                .iter()
                .chain(&module.dynamic_dependencies)
            {
                if !dependency.specifier.starts_with("./")
                    && !dependency.specifier.starts_with("../")
                {
                    continue;
                }
                for path in crate::project::module_candidates(&module.path, &dependency.specifier)
                    .into_iter()
                    .filter(|path| path.is_file())
                {
                    if visited.insert(path.clone()) {
                        pending.push(path);
                    }
                }
            }
        }
    }
    LoadedProjectSources {
        sources,
        load_errors,
        entry_paths,
    }
}

fn collect_checked_files(
    sources: Vec<ProjectSource>,
    mut entry_paths: HashMap<PathBuf, PathBuf>,
    items: Vec<ProjectCheckDiagnostic>,
) -> Vec<CheckedProjectFile> {
    let mut diagnostics = HashMap::<_, Vec<_>>::new();
    for item in items {
        diagnostics
            .entry(item.path)
            .or_default()
            .push(CheckDiagnostic {
                phase: item.phase,
                diagnostic: item.diagnostic,
            });
    }
    sources
        .into_iter()
        .map(|source| CheckedProjectFile {
            diagnostics: diagnostics.remove(&source.path).unwrap_or_default(),
            path: entry_paths.remove(&source.path).unwrap_or(source.path),
            source: source.source,
        })
        .collect()
}

/// Checks all entries in one linked project. Includes transitively imported
/// files and retains their source text for rendering diagnostics. Read errors
/// are reported separately so other readable entries can still be checked.
pub fn check_project_files_with_target(
    entries: &[PathBuf],
    target: CompilationTarget,
) -> (Vec<CheckedProjectFile>, Vec<Diagnostic>) {
    let loaded = load_project_sources(entries, target);
    let analysis = analyze_project_sources_with_target(&loaded.sources, target);
    let files = collect_checked_files(loaded.sources, loaded.entry_paths, analysis.diagnostics);
    (files, loaded.load_errors)
}

/// Checks all entries in one linked project and retains every module's
/// macro-expanded AST alongside the diagnostics.
///
/// The check pipeline has to expand compile-time macros to validate the
/// expanded program. Returning those expansions lets a backend emit code
/// without running the same macros a second time.
pub fn check_project_files_with_expansion(
    entries: &[PathBuf],
    target: CompilationTarget,
) -> (Vec<CheckedProjectFile>, ExpandedProject, Vec<Diagnostic>) {
    let loaded = load_project_sources(entries, target);
    let (analysis, expanded) =
        analyze_project_sources_with_target_and_expansion(&loaded.sources, target, true);
    let files = collect_checked_files(loaded.sources, loaded.entry_paths, analysis.diagnostics);
    (files, expanded, loaded.load_errors)
}

fn project_load_error(path: &Path, error: std::io::Error) -> Diagnostic {
    Diagnostic::error_with_code(
        Span::empty(0),
        "project-load",
        format!("failed to read project entry `{}`: {error}", path.display()),
    )
}

/// Checks a file-backed entry path.
pub fn check_path(path: impl AsRef<Path>) -> CheckResult {
    check_project(".", path)
}

/// Checks an already-parsed source file after running macro expansion.
///
/// Module imports are not available through this entry point; use
/// [`check_project`] or [`check_source_file_with_modules`] when imported macros
/// are required.
pub fn check_source_file(source_file: &ast::SourceFile) -> CheckResult {
    check_source_file_with_modules(source_file, &[])
}

pub fn check_source_file_with_modules(
    source_file: &ast::SourceFile,
    modules: &[MacroModule],
) -> CheckResult {
    check_source_ast(source_file, "", CompilationTarget::default(), modules, None)
}

pub fn check_editor_source(
    source_file: &ast::SourceFile,
    source: &str,
    target: CompilationTarget,
    types: &mut resolve::EditorTypes,
) -> CheckResult {
    check_source_ast(source_file, source, target, &[], Some(types))
}

fn check_source_text(
    source: &str,
    target: CompilationTarget,
    modules: &[MacroModule],
) -> CheckResult {
    let source_file = match parse_syntax(source) {
        Ok(source_file) => source_file,
        Err(diagnostics) => {
            return CheckResult {
                diagnostics: diagnostics
                    .into_iter()
                    .map(|diagnostic| CheckDiagnostic {
                        phase: CheckPhase::Parse,
                        diagnostic,
                    })
                    .collect(),
            };
        }
    };

    check_source_ast(&source_file, source, target, modules, None)
}

fn check_source_ast(
    source_file: &ast::SourceFile,
    source: &str,
    target: CompilationTarget,
    modules: &[MacroModule],
    editor_types: Option<&mut resolve::EditorTypes>,
) -> CheckResult {
    let semantics = crate::annotations::AnnotationSemantics::from_source(source_file, None);
    let filtered =
        crate::target::filter_source_file_with_semantics(source_file, target, &semantics);
    if !filtered.diagnostics.is_empty() {
        return check_result(CheckPhase::Validate, filtered.diagnostics);
    }
    let (compile_time_file, unavailable_functions) =
        if target.evaluation == EvaluationPhase::Runtime {
            let compile_time = crate::target::filter_source_file_with_semantics(
                source_file,
                CompilationTarget {
                    evaluation: EvaluationPhase::CompileTime,
                    ..target
                },
                &semantics,
            );
            if !compile_time.diagnostics.is_empty() {
                return check_result(CheckPhase::Validate, compile_time.diagnostics);
            }
            (compile_time.source_file, compile_time.unavailable_functions)
        } else {
            (
                filtered.source_file.clone(),
                filtered.unavailable_functions.clone(),
            )
        };
    let main = PathBuf::from("source.tsp");
    let compile_time_modules = [(main.clone(), compile_time_file)];
    let compile_time_linked = build_linked_project_from_asts(&compile_time_modules);
    let compile_time = crate::compile_time::Context::new(
        &compile_time_modules,
        compile_time_linked,
        HashMap::from([(main.clone(), unavailable_functions)]),
    )
    .with_current_module(&main);

    let filtered_semantics =
        crate::annotations::AnnotationSemantics::from_source(&filtered.source_file, None);
    let validation = validate_project_with_namespace_merges(
        &filtered.source_file,
        &filtered_semantics,
        compile_time.clone_context(),
    );
    if !validation.diagnostics.is_empty() {
        return check_result(CheckPhase::Validate, validation.diagnostics);
    }

    if target.evaluation == EvaluationPhase::Runtime {
        let diagnostics = compile_time.resolve_constant_operands(
            target,
            &[],
            &validation.module_expression_strings.computed_imports,
        );
        if !diagnostics.is_empty() {
            return check_result(CheckPhase::Resolve, diagnostics);
        }
    }

    let expansion = crate::macros::expand_file_with_source(
        &filtered.source_file,
        source,
        None,
        modules,
        target,
    );
    if !expansion.diagnostics.is_empty() {
        return check_result(CheckPhase::Expand, expansion.diagnostics);
    }

    let expanded_semantics =
        crate::annotations::AnnotationSemantics::from_source(&expansion.source_file, None);
    let validation = validate_project_with_namespace_merges(
        &expansion.source_file,
        &expanded_semantics,
        compile_time,
    );
    if !validation.diagnostics.is_empty() {
        return check_result(CheckPhase::Validate, validation.diagnostics);
    }

    let filtered = crate::target::FilteredSource {
        source_file: expansion.source_file,
        diagnostics: filtered.diagnostics,
        unavailable_functions: filtered.unavailable_functions,
        target: filtered.target,
        removed_spans: filtered.removed_spans,
    };
    CheckResult {
        diagnostics: resolve::resolve_filtered_with_strings(
            &filtered,
            validation.module_expression_strings,
            editor_types,
        )
        .diagnostics
        .into_iter()
        .map(|diagnostic| CheckDiagnostic {
            phase: CheckPhase::Resolve,
            diagnostic,
        })
        .collect(),
    }
}

fn check_result(phase: CheckPhase, diagnostics: Vec<Diagnostic>) -> CheckResult {
    CheckResult {
        diagnostics: diagnostics
            .into_iter()
            .map(|diagnostic| CheckDiagnostic { phase, diagnostic })
            .collect(),
    }
}

fn is_compile_time_export_diagnostic(
    source_files: &HashMap<PathBuf, &ast::SourceFile>,
    diagnostic: &crate::project::ProjectDiagnostic,
) -> bool {
    if diagnostic.diagnostic.code.as_deref() != Some("module-export-missing") {
        return false;
    }
    let message = diagnostic.diagnostic.message.as_str();
    let Some(target_and_rest) = message.strip_prefix("module `") else {
        return false;
    };
    let Some((target, rest)) = target_and_rest.split_once("` does not export `") else {
        return false;
    };
    let Some(name_end) = rest.find('`') else {
        return false;
    };
    let name = &rest[..name_end];
    let target = normalize_project_path(Path::new(target));
    if !source_files.contains_key(&target) {
        return false;
    }
    let mut visiting = HashSet::new();
    compile_time_exports(source_files, &target, &mut visiting).contains(name)
}

fn compile_time_exports(
    source_files: &HashMap<PathBuf, &ast::SourceFile>,
    path: &Path,
    visiting: &mut HashSet<PathBuf>,
) -> HashSet<String> {
    struct ImportBinding {
        source: String,
        imported: String,
        namespace: bool,
    }

    if !visiting.insert(path.to_path_buf()) {
        return HashSet::new();
    }
    let Some(source_file) = source_files.get(path) else {
        return HashSet::new();
    };
    let semantics = crate::annotations::AnnotationSemantics::from_source(source_file, None);
    let mut compile_time_functions = HashSet::new();
    for statement in &source_file.statements {
        let declaration = match &statement.kind {
            ast::StatementKind::Function(function) => function,
            ast::StatementKind::Export(export) => match &export.kind {
                ast::ExportKind::Declaration(inner)
                | ast::ExportKind::DefaultDeclaration(inner) => match &inner.kind {
                    ast::StatementKind::Function(function) => function,
                    _ => continue,
                },
                _ => continue,
            },
            _ => continue,
        };
        if declaration.annotations.iter().any(|annotation| {
            semantics.builtin_macro_for_annotation(annotation)
                == Some(crate::annotations::BuiltinMacro::Evaluation)
                && annotation.arguments.iter().any(|argument| {
                    let ast::AnnotationArgument::Expression(expression) = argument else {
                        return false;
                    };
                    semantics
                        .std_enum_member(expression, crate::annotations::StdEnum::EvaluationTarget)
                        == Some("CompileTime")
                })
        }) {
            compile_time_functions.insert(declaration.name.name.clone());
        }
    }

    let mut exports = HashSet::new();
    let mut imported = HashMap::new();
    for statement in &source_file.statements {
        let ast::StatementKind::Import(import) = &statement.kind else {
            continue;
        };
        if import.is_type_only {
            continue;
        }
        if let Some(default_import) = &import.default_import {
            imported.insert(
                default_import.name.clone(),
                ImportBinding {
                    source: import.source.value.clone(),
                    imported: "default".to_owned(),
                    namespace: false,
                },
            );
        }
        if let Some(namespace_import) = &import.namespace_import {
            imported.insert(
                namespace_import.name.clone(),
                ImportBinding {
                    source: import.source.value.clone(),
                    imported: String::new(),
                    namespace: true,
                },
            );
        }
        for specifier in &import.named_imports {
            if specifier.is_type_only {
                continue;
            }
            let imported_name = module_export_name(&specifier.imported);
            let local = specifier
                .local
                .as_ref()
                .map_or_else(|| imported_name.clone(), |local| local.name.clone());
            imported.insert(
                local,
                ImportBinding {
                    source: import.source.value.clone(),
                    imported: imported_name,
                    namespace: false,
                },
            );
        }
    }
    for statement in &source_file.statements {
        let ast::StatementKind::Export(export) = &statement.kind else {
            continue;
        };
        match &export.kind {
            ast::ExportKind::Declaration(declaration)
            | ast::ExportKind::DefaultDeclaration(declaration) => {
                if let ast::StatementKind::Function(function) = &declaration.kind {
                    if compile_time_functions.contains(&function.name.name) {
                        exports.insert(function.name.name.clone());
                    }
                }
            }
            ast::ExportKind::Named {
                is_type_only,
                source: None,
                specifiers,
            } => {
                for specifier in specifiers {
                    if *is_type_only || specifier.is_type_only {
                        continue;
                    }
                    let local = module_export_name(&specifier.local);
                    let exported = specifier
                        .exported
                        .as_ref()
                        .map_or_else(|| local.clone(), module_export_name);
                    if compile_time_functions.contains(&local) {
                        exports.insert(exported);
                        continue;
                    }
                    let Some(binding) = imported.get(&local) else {
                        continue;
                    };
                    if binding.namespace {
                        continue;
                    }
                    let Some(target) = project_source_target(source_files, path, &binding.source)
                    else {
                        continue;
                    };
                    if !compile_time_exports(source_files, &target, visiting)
                        .contains(&binding.imported)
                    {
                        continue;
                    }
                    exports.insert(exported);
                }
            }
            ast::ExportKind::Named {
                is_type_only: false,
                source: Some(source),
                specifiers,
            } => {
                let Some(target) = project_source_target(source_files, path, &source.value) else {
                    continue;
                };
                let target_exports = compile_time_exports(source_files, &target, visiting);
                for specifier in specifiers {
                    if specifier.is_type_only {
                        continue;
                    }
                    let local = module_export_name(&specifier.local);
                    if !target_exports.contains(&local) {
                        continue;
                    }
                    let exported = specifier
                        .exported
                        .as_ref()
                        .map_or_else(|| local.clone(), module_export_name);
                    exports.insert(exported);
                }
            }
            ast::ExportKind::All {
                is_type_only: false,
                namespace: None,
                source,
            } => {
                let Some(target) = project_source_target(source_files, path, &source.value) else {
                    continue;
                };
                exports.extend(compile_time_exports(source_files, &target, visiting));
            }
            ast::ExportKind::DefaultExpression(_)
            | ast::ExportKind::Named { .. }
            | ast::ExportKind::All { .. } => {}
        }
    }
    visiting.remove(path);
    exports
}

fn project_source_target(
    source_files: &HashMap<PathBuf, &ast::SourceFile>,
    from: &Path,
    specifier: &str,
) -> Option<PathBuf> {
    let targets = crate::project::module_candidates(from, specifier)
        .into_iter()
        .filter(|candidate| source_files.contains_key(candidate))
        .collect::<Vec<_>>();
    let [target] = targets.as_slice() else {
        return None;
    };
    Some(target.clone())
}

fn validate_project_with_namespace_merges(
    source_file: &ast::SourceFile,
    semantics: &crate::annotations::AnnotationSemantics,
    compile_time: crate::compile_time::Context<'_>,
) -> crate::validation::SourceValidation {
    let legal_merges = legal_namespace_merge_exports(source_file);
    let adjacent_namespaces =
        crate::project::adjacent_exported_namespace_origins(&source_file.statements);
    let mut validation = crate::validation::validate_with_semantics_and_compile_time(
        source_file,
        semantics,
        Some(compile_time),
    );
    validation.diagnostics.retain(|diagnostic| {
        !(is_legal_namespace_duplicate(diagnostic, &legal_merges)
            || (adjacent_namespaces.contains_key(&diagnostic.span)
                && diagnostic.message.starts_with("duplicate export name `")))
    });
    validation
}

fn legal_namespace_merge_exports(
    source_file: &ast::SourceFile,
) -> std::collections::HashSet<String> {
    let mut values = std::collections::HashSet::new();
    let mut namespaces = std::collections::HashSet::new();
    for statement in &source_file.statements {
        let declaration = match &statement.kind {
            ast::StatementKind::Export(export) => match &export.kind {
                ast::ExportKind::Declaration(declaration)
                | ast::ExportKind::DefaultDeclaration(declaration) => declaration.as_ref(),
                ast::ExportKind::DefaultExpression(_)
                | ast::ExportKind::Named { .. }
                | ast::ExportKind::All { .. } => continue,
            },
            _ => statement,
        };
        match &declaration.kind {
            ast::StatementKind::Class(class) => {
                values.insert(class.name.name.clone());
            }
            ast::StatementKind::Function(function) => {
                values.insert(function.name.name.clone());
            }
            ast::StatementKind::Enum(enum_declaration) => {
                values.insert(enum_declaration.name.name.clone());
            }
            ast::StatementKind::Namespace(namespace) => {
                if let Some(segment) = namespace.name.segments.first() {
                    namespaces.insert(segment.name.clone());
                }
            }
            _ => {}
        }
    }
    values.intersection(&namespaces).cloned().collect()
}

fn is_legal_namespace_duplicate(
    diagnostic: &Diagnostic,
    legal_merges: &std::collections::HashSet<String>,
) -> bool {
    diagnostic
        .message
        .strip_prefix("duplicate export name `")
        .and_then(|rest| rest.split_once('`'))
        .is_some_and(|(name, _)| legal_merges.contains(name))
}

fn project_entry_path(root: &Path, entry: &Path) -> PathBuf {
    if entry.is_absolute() {
        entry.to_path_buf()
    } else {
        root.join(entry)
    }
}
