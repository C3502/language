//! Maps compiler diagnostics onto LSP `publishDiagnostics` notifications.

use serde_json::{json, Value};
use tsp_diagnostics::{Diagnostic, Severity, SourceId, Span};

use crate::position::LineIndex;
use crate::workspace::Workspace;

/// Builds a `textDocument/publishDiagnostics` notification for `uri`.
pub fn publish_diagnostics(workspace: &mut Workspace, uri: &str) -> Value {
    let diagnostics = collect(workspace, uri);
    notification(uri, diagnostics)
}

/// Builds an empty `textDocument/publishDiagnostics` notification.
pub fn publish_empty(uri: &str) -> Value {
    notification(uri, Vec::new())
}

fn notification(uri: &str, diagnostics: Vec<Value>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": {
            "uri": uri,
            "diagnostics": diagnostics,
        },
    })
}

fn collect(workspace: &mut Workspace, uri: &str) -> Vec<Value> {
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return Vec::new();
    };
    let Some(model) = workspace.analysis(uri) else {
        return Vec::new();
    };
    let Some(module) = model.modules().iter().find(|module| module.path == path) else {
        return Vec::new();
    };
    let source_id = module.source_id;
    let Some(source) = model.sources().try_get(source_id) else {
        return Vec::new();
    };
    let text = source.text();
    let index = LineIndex::new(text);
    model
        .diagnostics()
        .iter()
        .filter_map(|diagnostic| to_lsp(diagnostic, source_id, text, &index))
        .collect()
}

fn to_lsp(
    diagnostic: &Diagnostic,
    source_id: SourceId,
    text: &str,
    index: &LineIndex,
) -> Option<Value> {
    let span = diagnostic_span(diagnostic, source_id)?;
    let mut value = json!({
        "range": index.span_range(text, span).to_json(),
        "severity": severity_code(diagnostic.severity),
        "source": "tsp",
        "message": diagnostic.message,
    });
    if let Some(code) = diagnostic.code {
        value["code"] = json!(code);
    }
    Some(value)
}

fn diagnostic_span(diagnostic: &Diagnostic, source_id: SourceId) -> Option<Span> {
    if let Some(label) = diagnostic
        .labels
        .iter()
        .find(|label| label.is_primary && label.span.source == source_id)
    {
        return Some(label.span);
    }
    if let Some(label) = diagnostic
        .labels
        .iter()
        .find(|label| label.span.source == source_id)
    {
        return Some(label.span);
    }
    if diagnostic.labels.is_empty() {
        return Some(Span::empty(source_id, 0));
    }
    None
}

fn severity_code(severity: Severity) -> u32 {
    match severity {
        Severity::Error => 1,
        Severity::Warning => 2,
        Severity::Info => 3,
    }
}
