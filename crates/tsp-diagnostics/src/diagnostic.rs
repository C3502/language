//! Diagnostic data model and collection.

use std::borrow::Cow;

use crate::Span;

/// Severity of a diagnostic.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

impl Severity {
    /// Lowercase name used in rendered output.
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }
}

/// A highlighted range attached to a diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub span: Span,
    pub message: Option<String>,
    pub is_primary: bool,
}

/// A compiler diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: Option<Cow<'static, str>>,
    pub message: String,
    pub labels: Vec<Label>,
    pub notes: Vec<String>,
}

impl Diagnostic {
    fn new(severity: Severity, message: impl Into<String>) -> Self {
        Self {
            severity,
            code: None,
            message: message.into(),
            labels: Vec::new(),
            notes: Vec::new(),
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self::new(Severity::Error, message)
    }

    pub fn warning(message: impl Into<String>) -> Self {
        Self::new(Severity::Warning, message)
    }

    pub fn info(message: impl Into<String>) -> Self {
        Self::new(Severity::Info, message)
    }

    pub fn with_code(mut self, code: impl Into<Cow<'static, str>>) -> Self {
        self.code = Some(code.into());
        self
    }

    pub fn with_primary(mut self, span: Span, message: impl Into<String>) -> Self {
        self.labels.push(Label {
            span,
            message: Some(message.into()),
            is_primary: true,
        });
        self
    }

    pub fn with_secondary(mut self, span: Span, message: impl Into<String>) -> Self {
        self.labels.push(Label {
            span,
            message: Some(message.into()),
            is_primary: false,
        });
        self
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }
}

/// Accumulates diagnostics produced during a compiler pass.
#[derive(Clone, Debug, Default)]
pub struct DiagnosticBag {
    diagnostics: Vec<Diagnostic>,
}

impl DiagnosticBag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
    }

    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error)
    }

    pub fn is_empty(&self) -> bool {
        self.diagnostics.is_empty()
    }

    pub fn len(&self) -> usize {
        self.diagnostics.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics.iter()
    }

    pub fn into_vec(self) -> Vec<Diagnostic> {
        self.diagnostics
    }

    pub fn extend(&mut self, diagnostics: impl IntoIterator<Item = Diagnostic>) {
        self.diagnostics.extend(diagnostics);
    }

    /// Drops diagnostics beyond `len`, used when a parser backtracks over a
    /// speculative parse.
    pub fn truncate(&mut self, len: usize) {
        self.diagnostics.truncate(len);
    }
}

impl IntoIterator for DiagnosticBag {
    type Item = Diagnostic;
    type IntoIter = std::vec::IntoIter<Diagnostic>;

    fn into_iter(self) -> Self::IntoIter {
        self.diagnostics.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SourceId;

    #[test]
    fn builder_collects_fields() {
        let span = Span::new(SourceId(0), 1, 2);
        let diag = Diagnostic::error("bad")
            .with_code("E0001")
            .with_primary(span, "here")
            .with_secondary(span, "also here")
            .with_note("first")
            .with_note("second");

        assert_eq!(diag.severity, Severity::Error);
        assert_eq!(diag.code.as_deref(), Some("E0001"));
        assert_eq!(diag.message, "bad");
        assert_eq!(diag.labels.len(), 2);
        assert!(diag.labels[0].is_primary);
        assert_eq!(diag.labels[0].message.as_deref(), Some("here"));
        assert!(!diag.labels[1].is_primary);
        assert_eq!(diag.notes, ["first", "second"]);
    }

    #[test]
    fn severity_constructors_and_names() {
        assert_eq!(Diagnostic::warning("w").severity, Severity::Warning);
        assert_eq!(Diagnostic::info("i").severity, Severity::Info);
        assert_eq!(Severity::Error.as_str(), "error");
        assert_eq!(Severity::Warning.as_str(), "warning");
        assert_eq!(Severity::Info.as_str(), "info");
    }

    #[test]
    fn bag_tracks_errors() {
        let mut bag = DiagnosticBag::new();
        assert!(!bag.has_errors());
        assert!(bag.is_empty());

        bag.push(Diagnostic::warning("w"));
        bag.push(Diagnostic::info("i"));
        assert!(!bag.has_errors());
        assert_eq!(bag.len(), 2);
        assert!(!bag.is_empty());
        assert_eq!(bag.iter().count(), 2);

        bag.extend([Diagnostic::error("e")]);
        assert!(bag.has_errors());

        let diagnostics = bag.into_vec();
        assert_eq!(diagnostics.len(), 3);
        assert_eq!(diagnostics[2].severity, Severity::Error);
    }

    #[test]
    fn bag_truncates_speculative_diagnostics() {
        let mut bag = DiagnosticBag::new();
        bag.push(Diagnostic::error("first"));
        let checkpoint = bag.len();
        bag.push(Diagnostic::error("speculative"));
        bag.truncate(checkpoint);
        assert_eq!(bag.len(), 1);
        assert_eq!(bag.iter().next().unwrap().message, "first");
    }
}
