use crate::span::Span;
use std::fmt;

/// Severity level of a compiler diagnostic.
///
/// Only Error diagnostics abort macro expansion, type checking and backend
/// builds. Warning and Info diagnostics are recorded and reported, but they
/// never stop the pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiagnosticSeverity {
    /// Informational diagnostic.
    Info,
    /// Error diagnostic; the only severity that aborts the pipeline.
    #[default]
    Error,
    /// Warning diagnostic.
    Warning,
}

impl DiagnosticSeverity {
    /// Returns true when the diagnostic must abort expansion/check/build.
    pub fn is_error(self) -> bool {
        matches!(self, DiagnosticSeverity::Error)
    }

    /// Returns the lowercase label used when the diagnostic is printed.
    pub fn as_str(self) -> &'static str {
        match self {
            DiagnosticSeverity::Info => "info",
            DiagnosticSeverity::Error => "error",
            DiagnosticSeverity::Warning => "warning",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub message: String,
    pub span: Span,
    pub code: Option<String>,
    /// Severity of the diagnostic; defaults to Error.
    pub severity: DiagnosticSeverity,
}

impl Diagnostic {
    pub fn error(span: Span, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            span,
            code: None,
            severity: DiagnosticSeverity::Error,
        }
    }

    pub fn error_with_code(
        span: Span,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            message: message.into(),
            span,
            code: Some(code.into()),
            severity: DiagnosticSeverity::Error,
        }
    }

    /// Creates a diagnostic with an explicit severity.
    pub fn with_severity(
        span: Span,
        severity: DiagnosticSeverity,
        code: Option<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            message: message.into(),
            span,
            code,
            severity,
        }
    }

    pub fn line_column(&self, source: &str) -> (usize, usize) {
        self.line_columns(source).0
    }

    pub fn line_columns(&self, source: &str) -> ((usize, usize), (usize, usize)) {
        (
            offset_line_column(source, self.span.start),
            offset_line_column(source, self.span.end),
        )
    }

    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    /// Replaces the diagnostic severity.
    pub fn with_severity_value(mut self, severity: DiagnosticSeverity) -> Self {
        self.severity = severity;
        self
    }

    /// Returns true when the diagnostic aborts the pipeline.
    pub fn is_error(&self) -> bool {
        self.severity.is_error()
    }
}

fn offset_line_column(source: &str, target: usize) -> (usize, usize) {
    let mut line = 1;
    let mut column = 1;

    for (offset, character) in source.char_indices() {
        if offset >= target {
            break;
        }

        if character == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }

    (line, column)
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} (bytes {}..{})",
            self.message, self.span.start, self.span.end
        )
    }
}
