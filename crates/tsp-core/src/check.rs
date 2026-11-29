use crate::ast;
use crate::diagnostic::Diagnostic;
use crate::project::{
    build_linked_project_from_asts, build_module_graph_with_target, normalize_project_path,
    ProjectSource,
};
use crate::target::CompilationTarget;
use crate::{parse_syntax, resolve, validate_source, MacroModule, Span};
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
    let mut diagnostics = build_module_graph_with_target(sources, target)
        .into_diagnostics()
        .into_iter()
        .map(|diagnostic| ProjectCheckDiagnostic {
            path: diagnostic.path,
            phase: CheckPhase::Project,
            diagnostic: diagnostic.diagnostic,
        })
        .collect::<Vec<_>>();

    let mut parsed = Vec::new();
    for source in sources {
        let path = normalize_project_path(&source.path);
        let source_file = match parse_syntax(&source.source) {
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

    let mut prepared = Vec::new();
    for (path, source, source_file) in parsed {
        let import_environment = raw_linked.import_environment(&path, &source_file);
        let semantics = crate::annotations::AnnotationSemantics::from_source(
            &source_file,
            Some(&import_environment),
        );
        let filtered =
            crate::target::filter_source_file_with_semantics(&source_file, target, &semantics);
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
        let filtered_semantics = crate::annotations::AnnotationSemantics::from_source(
            &filtered.source_file,
            Some(&import_environment),
        );
        let validation = validate_with_namespace_merges_and_semantics(
            &filtered.source_file,
            &filtered_semantics,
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
        let expansion =
            crate::macros::expand_file_with_source(&filtered.source_file, &source, None, &[]);
        if !expansion.diagnostics.is_empty() {
            diagnostics.extend(expansion.diagnostics.into_iter().map(|diagnostic| {
                ProjectCheckDiagnostic {
                    path: path.clone(),
                    phase: CheckPhase::Expand,
                    diagnostic,
                }
            }));
            continue;
        }
        let expanded_annotation_validation = crate::annotations::validate_with_imports(
            &expansion.source_file,
            Some(&import_environment),
        );
        if !expanded_annotation_validation.diagnostics.is_empty() {
            diagnostics.extend(expanded_annotation_validation.diagnostics.into_iter().map(
                |diagnostic| ProjectCheckDiagnostic {
                    path: path.clone(),
                    phase: CheckPhase::Validate,
                    diagnostic,
                },
            ));
            continue;
        }
        let validation = validate_with_namespace_merges_and_semantics(
            &expansion.source_file,
            &expanded_annotation_validation.semantics,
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
        prepared.push((path, filtered));
    }

    let linked = build_linked_project_from_asts(
        &prepared
            .iter()
            .map(|(path, filtered)| (path.clone(), filtered.source_file.clone()))
            .collect::<Vec<_>>(),
    );
    for (path, filtered) in &prepared {
        let environment = linked.import_environment(path, &filtered.source_file);
        let resolution = resolve::resolve_filtered_with_imports(filtered, Some(environment));
        diagnostics.extend(resolution.diagnostics.into_iter().map(|diagnostic| {
            ProjectCheckDiagnostic {
                path: path.clone(),
                phase: CheckPhase::Resolve,
                diagnostic,
            }
        }));
    }
    diagnostics
}

pub fn check(source: &str) -> CheckResult {
    check_source_text(source, None, CompilationTarget::default(), &[])
}

/// Checks an in-memory source file with explicit compile-time module sources.
pub fn check_with_modules(source: &str, modules: &[MacroModule]) -> CheckResult {
    check_source_text(source, None, CompilationTarget::default(), modules)
}

pub fn check_with_modules_and_target(
    source: &str,
    modules: &[MacroModule],
    target: CompilationTarget,
) -> CheckResult {
    check_source_text(source, None, target, modules)
}

/// Checks a file-backed project entry and recursively loads static relative
/// imports needed by compile-time macros.
pub fn check_project(root: impl AsRef<Path>, entry: impl AsRef<Path>) -> CheckResult {
    check_project_with_target(root, entry, CompilationTarget::default())
}

pub fn check_project_with_target(
    root: impl AsRef<Path>,
    entry: impl AsRef<Path>,
    target: CompilationTarget,
) -> CheckResult {
    let path = project_entry_path(root.as_ref(), entry.as_ref());
    let source = match std::fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) => {
            return CheckResult {
                diagnostics: vec![CheckDiagnostic {
                    phase: CheckPhase::Validate,
                    diagnostic: Diagnostic::error_with_code(
                        Span::empty(0),
                        "project-load",
                        format!("failed to read project entry `{}`: {error}", path.display()),
                    ),
                }],
            };
        }
    };
    check_source_text(&source, Some(&path), target, &[])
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
    let validation = validate_with_namespace_merges(source_file);
    if !validation.is_empty() {
        return check_result(CheckPhase::Validate, validation);
    }
    let expansion = crate::macros::expand_file(source_file, modules);
    if !expansion.diagnostics.is_empty() {
        return check_result(CheckPhase::Expand, expansion.diagnostics);
    }
    let validation = validate_with_namespace_merges(&expansion.source_file);
    if !validation.is_empty() {
        return check_result(CheckPhase::Validate, validation);
    }
    check_result(
        CheckPhase::Resolve,
        resolve::resolve(&expansion.source_file).diagnostics,
    )
}

fn check_source_text(
    source: &str,
    path: Option<&Path>,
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

    let semantics = crate::annotations::AnnotationSemantics::from_source(&source_file, None);
    let filtered =
        crate::target::filter_source_file_with_semantics(&source_file, target, &semantics);
    if !filtered.diagnostics.is_empty() {
        return check_result(CheckPhase::Validate, filtered.diagnostics);
    }
    let filtered_semantics =
        crate::annotations::AnnotationSemantics::from_source(&filtered.source_file, None);
    let validation =
        validate_with_namespace_merges_and_semantics(&filtered.source_file, &filtered_semantics);
    if !validation.is_empty() {
        return CheckResult {
            diagnostics: validation
                .into_iter()
                .map(|diagnostic| CheckDiagnostic {
                    phase: CheckPhase::Validate,
                    diagnostic,
                })
                .collect(),
        };
    }

    let expansion =
        crate::macros::expand_file_with_source(&filtered.source_file, source, path, modules);
    if !expansion.diagnostics.is_empty() {
        return CheckResult {
            diagnostics: expansion
                .diagnostics
                .into_iter()
                .map(|diagnostic| CheckDiagnostic {
                    phase: CheckPhase::Expand,
                    diagnostic,
                })
                .collect(),
        };
    }

    let expanded_annotation_validation = crate::annotations::validate(&expansion.source_file);
    if !expanded_annotation_validation.diagnostics.is_empty() {
        return check_result(
            CheckPhase::Validate,
            expanded_annotation_validation.diagnostics,
        );
    }
    let validation = validate_with_namespace_merges_and_semantics(
        &expansion.source_file,
        &expanded_annotation_validation.semantics,
    );
    if !validation.is_empty() {
        return CheckResult {
            diagnostics: validation
                .into_iter()
                .map(|diagnostic| CheckDiagnostic {
                    phase: CheckPhase::Validate,
                    diagnostic,
                })
                .collect(),
        };
    }

    let filtered = crate::target::FilteredSource {
        source_file: expansion.source_file,
        diagnostics: filtered.diagnostics,
        unavailable_functions: filtered.unavailable_functions,
        target: filtered.target,
        removed_spans: filtered.removed_spans,
    };
    CheckResult {
        diagnostics: resolve::resolve_filtered(&filtered)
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

fn validate_with_namespace_merges(source_file: &ast::SourceFile) -> Vec<Diagnostic> {
    let legal_merges = legal_namespace_merge_exports(source_file);
    validate_source(source_file)
        .into_iter()
        .filter(|diagnostic| !is_legal_namespace_duplicate(diagnostic, &legal_merges))
        .collect()
}

fn validate_with_namespace_merges_and_semantics(
    source_file: &ast::SourceFile,
    semantics: &crate::annotations::AnnotationSemantics,
) -> Vec<Diagnostic> {
    let legal_merges = legal_namespace_merge_exports(source_file);
    crate::validation::validate_with_semantics(source_file, semantics)
        .into_iter()
        .filter(|diagnostic| !is_legal_namespace_duplicate(diagnostic, &legal_merges))
        .collect()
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
