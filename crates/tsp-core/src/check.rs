use crate::diagnostic::Diagnostic;
use crate::{parse_syntax, resolve, validate_source};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckPhase {
    Parse,
    Validate,
    Expand,
    Resolve,
}

impl CheckPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Parse => "parse",
            Self::Validate => "validate",
            Self::Expand => "expand",
            Self::Resolve => "resolve",
        }
    }

    pub fn fallback_code(self) -> &'static str {
        match self {
            Self::Parse => "parse-error",
            Self::Validate => "validation-error",
            Self::Expand => "macro-error",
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

impl CheckResult {
    pub fn is_empty(&self) -> bool {
        self.diagnostics.is_empty()
    }
}

pub fn check(source: &str) -> CheckResult {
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

    let validation = validate_source(&source_file);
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

    let expansion = crate::macros::expand_file(&source_file, &[]);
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

    CheckResult {
        diagnostics: resolve(&expansion.source_file)
            .diagnostics
            .into_iter()
            .map(|diagnostic| CheckDiagnostic {
                phase: CheckPhase::Resolve,
                diagnostic,
            })
            .collect(),
    }
}
