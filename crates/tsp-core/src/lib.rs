#![forbid(unsafe_code)]

mod annotations;
pub mod ast;
mod ast_parse_api;
pub mod check;
mod compile_time;
pub mod diagnostic;
pub mod lexer;
mod macro_imports;
mod macros;
pub mod operator;
pub mod parser;
pub mod project;
pub mod resolve;
pub mod span;
mod static_module_path;
pub mod stdlib;
pub mod stdlib_sources;
pub mod target;
mod validation;

use std::path::Path;

pub use check::{
    check, check_path, check_project, check_project_sources, check_project_sources_with_target,
    check_project_with_target, check_source_file, check_source_file_with_modules,
    check_with_modules, check_with_modules_and_target, CheckDiagnostic, CheckPhase, CheckResult,
    ProjectCheckDiagnostic,
};
pub use diagnostic::Diagnostic;
pub use macros::{MacroExpansion, MacroModule};
pub use parser::{
    parse, parse_for_path, parse_syntax, parse_syntax_for_path, parse_syntax_with_kind,
    parse_with_kind, validate_source,
};
/// Resolves an AST that has already been macro-expanded.
///
/// This entry point intentionally does not run `expand`; use [`check`],
/// [`resolve_source`], or [`check_project`] when macro expansion is required.
pub use resolve::resolve;
/// Parses, macro-expands, and resolves an in-memory source file.
pub use resolve::resolve_source;
pub use resolve::Resolution;
pub use span::Span;
pub use target::{
    filter_source_file, Architecture, CompilationTarget, EvaluationPhase, FilteredSource, Platform,
};

/// Parses and macro-expands an in-memory source file.
///
/// Relative module imports cannot be loaded from the filesystem through this
/// entry point. Use [`expand_project`] for a file-backed project, or
/// [`expand_with_modules`] when the module sources are already in memory.
pub fn expand(source: &str) -> Result<ast::SourceFile, Vec<Diagnostic>> {
    expand_with_modules(source, &[])
}

/// Parses and macro-expands an in-memory source file with module sources.
///
/// Explicit modules may import other explicit modules by their exact
/// `MacroModule::specifier`. They are evaluated as compile-time modules only;
/// their top-level runtime statements are never executed.
pub fn expand_with_modules(
    source: &str,
    modules: &[MacroModule],
) -> Result<ast::SourceFile, Vec<Diagnostic>> {
    let source_file = parse_syntax(source)?;
    let annotation_validation = annotations::validate(&source_file);
    if !annotation_validation.diagnostics.is_empty() {
        return Err(annotation_validation.diagnostics);
    }
    let validation =
        validation::validate_with_semantics(&source_file, &annotation_validation.semantics);
    if !validation.is_empty() {
        return Err(validation);
    }

    let expansion = macros::expand_file_with_source(&source_file, source, None, modules);
    if !expansion.diagnostics.is_empty() {
        return Err(expansion.diagnostics);
    }

    let expanded_annotation_validation = annotations::validate(&expansion.source_file);
    if !expanded_annotation_validation.diagnostics.is_empty() {
        return Err(expanded_annotation_validation.diagnostics);
    }
    let validation = validation::validate_with_semantics(
        &expansion.source_file,
        &expanded_annotation_validation.semantics,
    );
    if !validation.is_empty() {
        return Err(validation);
    }
    Ok(expansion.source_file)
}

/// Parses and macro-expands a file-backed project entry.
///
/// `root` is the project directory and `entry` is either relative to it or an
/// absolute path. Static relative macro imports are resolved recursively from
/// the importing file, without executing module top-level code.
pub fn expand_project(
    root: impl AsRef<Path>,
    entry: impl AsRef<Path>,
) -> Result<ast::SourceFile, Vec<Diagnostic>> {
    expand_project_with_target(root, entry, CompilationTarget::default())
}

/// Parses and macro-expands a file-backed entry path.
pub fn expand_path(path: impl AsRef<Path>) -> Result<ast::SourceFile, Vec<Diagnostic>> {
    expand_project(".", path)
}

pub fn expand_project_with_target(
    root: impl AsRef<Path>,
    entry: impl AsRef<Path>,
    target: CompilationTarget,
) -> Result<ast::SourceFile, Vec<Diagnostic>> {
    let path = project_entry_path(root.as_ref(), entry.as_ref());
    let source = match std::fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) => {
            return Err(vec![Diagnostic::error_with_code(
                Span::empty(0),
                "project-load",
                format!("failed to read project entry `{}`: {error}", path.display()),
            )]);
        }
    };
    let source_file = parse_syntax_for_path(&source, &path)?;
    let imports = macros::expansion_import_environment(&source_file, &path);
    let semantics = annotations::AnnotationSemantics::from_source(&source_file, Some(&imports));
    let filtered = target::filter_source_file_with_semantics(&source_file, target, &semantics);
    if !filtered.diagnostics.is_empty() {
        return Err(filtered.diagnostics);
    }
    let filtered_semantics =
        annotations::AnnotationSemantics::from_source(&filtered.source_file, Some(&imports));
    let validation =
        validation::validate_with_semantics(&filtered.source_file, &filtered_semantics);
    if !validation.is_empty() {
        return Err(validation);
    }
    let expansion = macros::expand_project_file(&filtered.source_file, &source, &path);
    if !expansion.diagnostics.is_empty() {
        return Err(expansion.diagnostics);
    }
    let expanded_semantics =
        annotations::AnnotationSemantics::from_source(&expansion.source_file, Some(&imports));
    let expanded_annotation_validation =
        annotations::validate_with_semantics(&expansion.source_file, &expanded_semantics);
    if !expanded_annotation_validation.diagnostics.is_empty() {
        return Err(expanded_annotation_validation.diagnostics);
    }
    let validation = validation::validate_with_semantics(
        &expansion.source_file,
        &expanded_annotation_validation.semantics,
    );
    if !validation.is_empty() {
        return Err(validation);
    }
    Ok(expansion.source_file)
}

pub fn resolve_source_with_target(
    source: &str,
    target: CompilationTarget,
) -> Result<ast::SourceFile, Vec<Diagnostic>> {
    let source_file = parse_syntax(source)?;
    let semantics = annotations::AnnotationSemantics::from_source(&source_file, None);
    let filtered = target::filter_source_file_with_semantics(&source_file, target, &semantics);
    if !filtered.diagnostics.is_empty() {
        return Err(filtered.diagnostics);
    }
    let filtered_semantics =
        annotations::AnnotationSemantics::from_source(&filtered.source_file, None);
    let validation =
        validation::validate_with_semantics(&filtered.source_file, &filtered_semantics);
    if !validation.is_empty() {
        return Err(validation);
    }

    let expansion = macros::expand_file_with_source(&filtered.source_file, source, None, &[]);
    if !expansion.diagnostics.is_empty() {
        return Err(expansion.diagnostics);
    }
    let expanded_annotation_validation = annotations::validate(&expansion.source_file);
    if !expanded_annotation_validation.diagnostics.is_empty() {
        return Err(expanded_annotation_validation.diagnostics);
    }
    let validation = validation::validate_with_semantics(
        &expansion.source_file,
        &expanded_annotation_validation.semantics,
    );
    if !validation.is_empty() {
        return Err(validation);
    }

    let filtered = target::FilteredSource {
        source_file: expansion.source_file,
        diagnostics: filtered.diagnostics,
        unavailable_functions: filtered.unavailable_functions,
        target: filtered.target,
        removed_spans: filtered.removed_spans,
    };
    let resolution = resolve::resolve_filtered(&filtered);
    if resolution.diagnostics.is_empty() {
        Ok(filtered.source_file)
    } else {
        Err(resolution.diagnostics)
    }
}

pub fn check_with_target(source: &str, target: CompilationTarget) -> CheckResult {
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

    let semantics = annotations::AnnotationSemantics::from_source(&source_file, None);
    let filtered = target::filter_source_file_with_semantics(&source_file, target, &semantics);
    if !filtered.diagnostics.is_empty() {
        return CheckResult {
            diagnostics: filtered
                .diagnostics
                .into_iter()
                .map(|diagnostic| CheckDiagnostic {
                    phase: CheckPhase::Validate,
                    diagnostic,
                })
                .collect(),
        };
    }
    let filtered_semantics =
        annotations::AnnotationSemantics::from_source(&filtered.source_file, None);
    let validation =
        validation::validate_with_semantics(&filtered.source_file, &filtered_semantics);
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

    let expansion = macros::expand_file_with_source(&filtered.source_file, source, None, &[]);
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

    let expanded_annotation_validation = annotations::validate(&expansion.source_file);
    if !expanded_annotation_validation.diagnostics.is_empty() {
        return CheckResult {
            diagnostics: expanded_annotation_validation
                .diagnostics
                .into_iter()
                .map(|diagnostic| CheckDiagnostic {
                    phase: CheckPhase::Validate,
                    diagnostic,
                })
                .collect(),
        };
    }
    let validation = validation::validate_with_semantics(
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

    let filtered = target::FilteredSource {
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

fn project_entry_path(root: &Path, entry: &Path) -> std::path::PathBuf {
    if entry.is_absolute() {
        entry.to_path_buf()
    } else {
        root.join(entry)
    }
}
