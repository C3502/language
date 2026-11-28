use crate::span::Span;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub message: String,
    pub span: Span,
    pub code: Option<String>,
}

impl Diagnostic {
    pub fn error(span: Span, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            span,
            code: None,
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
