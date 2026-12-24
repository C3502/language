//! Pattern AST nodes (grammar.ebnf 4.8).
//!
//! Covers match patterns, binding patterns, and the restricted pattern forms
//! used by array destructuring and enum payloads.

use super::expr::Literal;
use super::ty::TypeNode;
use super::{Ident, NodeId, QualifiedName};
use tsp_diagnostics::Span;

/// A pattern with a stable node identity and source span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub id: NodeId,
    pub kind: PatternKind,
    pub span: Span,
}

/// All pattern forms allowed in match arms, catch clauses, and enum arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternKind {
    Or(Vec<Pattern>),
    Ident {
        is_mutable: bool,
        name: Ident,
    },
    Wildcard,
    Literal(Literal),
    FloatConstant(FloatConstant),
    Type {
        is_mutable: bool,
        name: Ident,
        ty: TypeNode,
    },
    Array {
        elements: Vec<Option<Pattern>>,
        rest: Option<Box<Pattern>>,
    },
    Enum {
        path: QualifiedName,
        args: Option<Vec<Pattern>>,
    },
}

/// The three float constant patterns: `NaN`, `Infinity`, `-Infinity`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FloatConstant {
    NaN,
    Infinity,
    NegInfinity,
}

/// A pattern in binding position: identifier or array destructuring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingPattern {
    Ident {
        is_mutable: bool,
        name: Ident,
        span: Span,
    },
    Array {
        elements: Vec<Option<BindingPattern>>,
        rest: Option<Box<BindingPattern>>,
        span: Span,
    },
}
