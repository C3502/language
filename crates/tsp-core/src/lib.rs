#![forbid(unsafe_code)]

pub mod analysis;
mod annotations;
pub mod ast;
pub mod ast_helpers;
mod ast_parse_api;
pub mod check;
mod compile_time;
mod control_flow;
pub mod diagnostic;
mod evaluation;
pub mod lexer;
mod macro_imports;
mod macros;
pub mod operator;
pub mod parser;
mod pattern_values;
pub mod project;
pub mod resolve;
pub mod span;
mod static_module_path;
pub mod stdlib;
pub mod stdlib_sources;
pub mod target;
pub mod tree_shake;
mod validation;

use std::path::{Path, PathBuf};

pub use analysis::{
    extract_module_doc_comment, find_inactive_target_spans, find_unused_imports, InactiveCodeSpan,
    UnusedImportSpan,
};
pub use check::{
    check, check_path, check_project, check_project_files_with_expansion, check_project_sources,
    check_project_sources_with_target, check_project_with_target, check_source_file,
    check_source_file_with_modules, check_with_modules, check_with_modules_and_target,
    CheckDiagnostic, CheckPhase, CheckResult, ExpandedProject, ProjectCheckDiagnostic,
};
pub use diagnostic::{Diagnostic, DiagnosticSeverity};
pub use macros::{MacroExpansion, MacroModule};
pub use parser::{
    parse, parse_for_path, parse_syntax, parse_syntax_for_path, parse_syntax_recovering_for_path,
    parse_syntax_recovering_with_kind, parse_syntax_with_kind, parse_with_kind, validate_source,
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
pub use tree_shake::{tree_shake_file, tree_shake_project, TreeShakeRoots};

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
    let main = PathBuf::from("source.tsp");
    let files = [(main.clone(), source_file)];
    compile_time::with_program(&files, &main, CompilationTarget::default(), |context, _| {
        validate_expansion(
            &files[0].1,
            None,
            context,
            CompilationTarget::default(),
            || {
                macros::expand_file_with_source(
                    &files[0].1,
                    source,
                    None,
                    modules,
                    CompilationTarget::default(),
                )
            },
        )
    })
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
    let files = macros::expansion_source_files(&source_file, &path);
    let entry = &files[0].0;
    compile_time::with_program(&files, entry, target, |context, imports| {
        let semantics = annotations::AnnotationSemantics::from_source(&source_file, Some(imports));
        let filtered = target::filter_source_file_with_semantics(&source_file, target, &semantics);
        if !filtered.diagnostics.is_empty() {
            return Err(filtered.diagnostics);
        }
        validate_expansion(
            &filtered.source_file,
            Some(imports),
            context,
            target,
            || macros::expand_project_file(&filtered.source_file, &source, &path, target),
        )
    })
}

fn validate_expansion(
    file: &ast::SourceFile,
    imports: Option<&project::LinkedImportEnvironment>,
    context: compile_time::Context<'_>,
    target: CompilationTarget,
    expand: impl FnOnce() -> MacroExpansion,
) -> Result<ast::SourceFile, Vec<Diagnostic>> {
    let validate = |file: &ast::SourceFile| {
        let semantics = annotations::AnnotationSemantics::from_source(file, imports);
        let result = validation::validate_with_semantics_and_compile_time(
            file,
            &semantics,
            Some(context.clone_context()),
        );
        if result.diagnostics.is_empty() {
            Ok(result.module_expression_strings)
        } else {
            Err(result.diagnostics)
        }
    };
    let strings = validate(file)?;
    let diagnostics = context.resolve_constant_operands(target, &[], &strings.computed_imports);
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    let expanded = expand();
    let fatal = expanded
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity.is_error())
        .cloned()
        .collect::<Vec<_>>();
    if !fatal.is_empty() {
        return Err(fatal);
    }
    validate(&expanded.source_file)?;
    Ok(expanded.source_file)
}

pub fn resolve_source_with_target(
    source: &str,
    target: CompilationTarget,
) -> Result<ast::SourceFile, Vec<Diagnostic>> {
    resolve_source_with_kind_and_target(source, ast::SourceFileKind::Source, target)
}

/// Resolves a single source using its declaration context and compilation target.
pub fn resolve_source_with_kind_and_target(
    source: &str,
    kind: ast::SourceFileKind,
    target: CompilationTarget,
) -> Result<ast::SourceFile, Vec<Diagnostic>> {
    let source_file = parse_syntax_with_kind(source, kind)?;
    let semantics = annotations::AnnotationSemantics::from_source(&source_file, None);
    let filtered = target::filter_source_file_with_semantics(&source_file, target, &semantics);
    if !filtered.diagnostics.is_empty() {
        return Err(filtered.diagnostics);
    }
    let main = PathBuf::from("source.tsp");
    let files = [(main.clone(), source_file)];
    let expanded = compile_time::with_program(&files, &main, target, |context, _| {
        validate_expansion(&filtered.source_file, None, context, target, || {
            macros::expand_file_with_source(&filtered.source_file, source, None, &[], target)
        })
    })?;
    let filtered = target::FilteredSource {
        source_file: expanded,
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
    check_with_modules_and_target(source, &[], target)
}

fn project_entry_path(root: &Path, entry: &Path) -> std::path::PathBuf {
    if entry.is_absolute() {
        entry.to_path_buf()
    } else {
        root.join(entry)
    }
}
