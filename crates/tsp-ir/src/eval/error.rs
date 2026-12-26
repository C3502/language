//! Public errors from Core IR evaluation.

use super::value::RuntimeValue;
use std::fmt;

/// Errors reported by the unified Core IR evaluator.
#[derive(Clone, Debug, PartialEq)]
pub enum EvalError {
    /// An explicit runtime trap (overflow, division by zero, checked cast
    /// failure, non-exhaustive match, ...).
    Trap(String),
    /// The active capability profile denied a feature.
    CapabilityDenied(&'static str),
    /// The step budget was exhausted.
    StepLimitExceeded,
    /// The call-depth budget was exhausted.
    DepthLimitExceeded,
    /// A rejected promise escaped without a handler.
    UnhandledRejection(RuntimeValue),
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Trap(message) => write!(f, "trap: {message}"),
            Self::CapabilityDenied(feature) => {
                write!(f, "capability denied: {feature}")
            }
            Self::StepLimitExceeded => write!(f, "step limit exceeded"),
            Self::DepthLimitExceeded => write!(f, "call depth limit exceeded"),
            Self::UnhandledRejection(value) => {
                write!(f, "unhandled promise rejection: {}", value.stringify())
            }
        }
    }
}

impl std::error::Error for EvalError {}
