//! Human-readable and structured command diagnostics.

use std::{path::Path, process::ExitCode};
use tsp_diagnostics::{render_all, SourceMap};

pub(crate) fn report_read_error(path: &Path, error: &std::io::Error, json: bool) -> ExitCode {
    if json {
        let payload = serde_json::json!({
            "file": path.display().to_string(),
            "success": false,
            "error": error.to_string(),
            "errorCount": 0,
            "warningCount": 0,
            "diagnostics": [],
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string())
        );
    } else {
        eprintln!("error: failed to read {}: {error}", path.display());
    }
    ExitCode::FAILURE
}

/// Serializes one diagnostic into the JSON shape emitted by `tsp check --json`.
fn diagnostic_json(
    diagnostic: &tsp_diagnostics::Diagnostic,
    sources: &SourceMap,
) -> serde_json::Value {
    use serde_json::{json, Value};
    let labels: Vec<Value> = diagnostic
        .labels
        .iter()
        .map(|label| {
            let location = sources.try_get(label.span.source).map(|file| {
                let start = file.line_col(label.span.start);
                let end = file.line_col(label.span.end);
                (
                    file.path().to_string(),
                    start.line,
                    start.column,
                    end.line,
                    end.column,
                )
            });
            match location {
                Some((path, line, column, end_line, end_column)) => json!({
                    "primary": label.is_primary,
                    "message": label.message,
                    "file": path,
                    "line": line,
                    "column": column,
                    "endLine": end_line,
                    "endColumn": end_column,
                }),
                None => json!({
                    "primary": label.is_primary,
                    "message": label.message,
                    "file": null,
                    "line": null,
                    "column": null,
                    "endLine": null,
                    "endColumn": null,
                }),
            }
        })
        .collect();
    json!({
        "severity": diagnostic.severity.as_str(),
        "code": diagnostic.code,
        "message": diagnostic.message,
        "notes": diagnostic.notes,
        "labels": labels,
    })
}

pub(crate) fn finish_check(
    path: &Path,
    json: bool,
    diagnostics: &[tsp_diagnostics::Diagnostic],
    sources: &SourceMap,
    summary: &str,
) -> ExitCode {
    let error_count = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == tsp_diagnostics::Severity::Error)
        .count();
    let warning_count = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == tsp_diagnostics::Severity::Warning)
        .count();
    if json {
        let payload = serde_json::json!({
            "file": path.display().to_string(),
            "success": error_count == 0,
            "errorCount": error_count,
            "warningCount": warning_count,
            "diagnostics": diagnostics.iter().map(|diagnostic| diagnostic_json(diagnostic, sources)).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string())
        );
    } else if !diagnostics.is_empty() {
        eprintln!("{}", render_all(diagnostics, sources));
    }
    if error_count > 0 {
        return ExitCode::FAILURE;
    }
    if !json {
        if warning_count > 0 {
            println!("{summary}, 0 errors, {warning_count} warning(s)");
        } else {
            println!("{summary}, 0 errors");
        }
    }
    ExitCode::SUCCESS
}

pub(crate) fn report_native_error(error: String) {
    if error.starts_with("error") {
        eprintln!("{error}");
    } else {
        eprintln!("error: {error}");
    }
}
