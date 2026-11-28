#![forbid(unsafe_code)]

mod annotations;
pub mod ast;
pub mod check;
pub mod diagnostic;
pub mod lexer;
mod macros;
pub mod operator;
pub mod parser;
pub mod project;
pub mod resolve;
pub mod span;
pub mod stdlib;
pub mod target;
mod validation;

pub use check::{check, CheckDiagnostic, CheckPhase, CheckResult};
pub use diagnostic::Diagnostic;
pub use macros::{MacroExpansion, MacroModule};
pub use parser::{parse, parse_syntax, validate_source};
pub use resolve::{resolve, resolve_source, Resolution};
pub use span::Span;
pub use target::{
    filter_source_file, Architecture, CompilationTarget, EvaluationPhase, FilteredSource, Platform,
};

pub fn expand(source: &str) -> Result<ast::SourceFile, Vec<Diagnostic>> {
    expand_with_modules(source, &[])
}

pub fn expand_with_modules(
    source: &str,
    modules: &[MacroModule],
) -> Result<ast::SourceFile, Vec<Diagnostic>> {
    let source_file = parse_syntax(source)?;
    let validation = validate_source(&source_file);
    if !validation.is_empty() {
        return Err(validation);
    }

    let expansion = macros::expand_file(&source_file, modules);
    if !expansion.diagnostics.is_empty() {
        return Err(expansion.diagnostics);
    }

    let validation = validate_source(&expansion.source_file);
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
    let filtered = target::filter_source_file(&source_file, target);
    let validation = validate_source(&filtered.source_file);
    if !validation.is_empty() {
        return Err(validation);
    }

    let expansion = macros::expand_file(&filtered.source_file, &[]);
    if !expansion.diagnostics.is_empty() {
        return Err(expansion.diagnostics);
    }
    let validation = validate_source(&expansion.source_file);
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

    let filtered = target::filter_source_file(&source_file, target);
    let validation = validate_source(&filtered.source_file);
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

    let expansion = macros::expand_file(&filtered.source_file, &[]);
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

    let validation = validate_source(&expansion.source_file);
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
