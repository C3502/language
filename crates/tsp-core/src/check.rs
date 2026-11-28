use crate::diagnostic::Diagnostic;
use crate::{parse, resolve};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckPhase {
    Parse,
    Resolve,
}

impl CheckPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Parse => "parse",
            Self::Resolve => "resolve",
        }
    }

    pub fn fallback_code(self) -> &'static str {
        match self {
            Self::Parse => "parse-error",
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
    let source_file = match parse(source) {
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

    CheckResult {
        diagnostics: resolve(&source_file)
            .diagnostics
            .into_iter()
            .map(|diagnostic| CheckDiagnostic {
                phase: CheckPhase::Resolve,
                diagnostic,
            })
            .collect(),
    }
}
