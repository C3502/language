//! Typed failures at the macro-AST contract boundary.

use std::fmt;

/// A failure while operating on a compile-time `std/ast` value.
///
/// Missing members and declared-but-unimplemented operations have separate
/// variants. Neither is represented by an `undefined` runtime value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AstError {
    /// The manifest declares this operation, but Wave 1 has no implementation.
    UnsupportedAstOperation {
        /// Stable qualified operation spelling, for example `QualifiedName.create`.
        operation: String,
    },
    /// No such member exists on the concrete interface (for example `Node.name`).
    UndeclaredMember {
        /// Interface on which the read was attempted.
        kind: String,
        /// Requested member spelling.
        member: String,
    },
    /// A declared operation received an invalid receiver, argument, or state.
    InvalidAstOperation {
        /// Qualified operation spelling.
        operation: String,
        /// Concrete reason the operation could not be completed.
        detail: String,
    },
}

impl AstError {
    /// Constructs an undeclared-member failure, rather than a missing value.
    pub fn undeclared(kind: &str, member: &str) -> Self {
        Self::UndeclaredMember {
            kind: kind.into(),
            member: member.into(),
        }
    }

    /// Constructs the diagnostic required for an unimplemented contract row.
    pub fn unsupported(operation: impl Into<String>) -> Self {
        Self::UnsupportedAstOperation {
            operation: operation.into(),
        }
    }

    /// Constructs an argument/state failure for an implemented operation.
    pub fn invalid(operation: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::InvalidAstOperation {
            operation: operation.into(),
            detail: detail.into(),
        }
    }
}

impl fmt::Display for AstError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedAstOperation { operation } => write!(
                formatter,
                "UnsupportedAstOperation: `{operation}` is declared by std/ast but is not implemented"
            ),
            Self::UndeclaredMember { kind, member } => {
                write!(formatter, "property `{member}` is not declared on `{kind}`")
            }
            Self::InvalidAstOperation { operation, detail } => {
                write!(formatter, "invalid `{operation}` call: {detail}")
            }
        }
    }
}

impl std::error::Error for AstError {}
