//! Pure, immutable syntax AST for TSP.
//!
//! Mirrors grammar.ebnf sections 4.2–4.8 one-to-one. Nodes carry only spans,
//! [`NodeId`] handles, and raw literal text; no semantic information is stored.

pub mod decl;
pub mod expr;
pub mod pattern;
pub mod stmt;
pub mod ty;

pub use decl::*;
pub use expr::*;
pub use pattern::*;
pub use stmt::*;
pub use ty::*;

use tsp_diagnostics::{SourceId, Span};

/// Stable identity of an AST node within a source file.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

/// A parsed source file: a sequence of module items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub source: SourceId,
    pub items: Vec<ModuleItem>,
    pub span: Span,
}

/// A top-level or namespace item (4.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleItem {
    Import(ImportDeclaration),
    Export(ExportDeclaration),
    ExportDefault(ExportDefaultDeclaration),
    Statement(Statement),
}

/// An identifier with its source span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

/// A dotted name such as `A.B.C`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualifiedName {
    pub parts: Vec<Ident>,
    pub span: Span,
}

/// A macro annotation such as `@inline` or `@derive(Clone)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    pub name: QualifiedName,
    pub arguments: Option<Vec<AnnotationArg>>,
    pub span: Span,
}

/// One argument of a macro annotation.
///
/// Ordinary annotation arguments are expressions (`@Platform(PlatformTarget.Windows)`,
/// `@Implementation("./x")`). Annotation arguments that are syntactically generic
/// type references (`@Inject(Repository<User>)`, `@Throws(MyError<Int>)`) are
/// parsed as types so `<`/`>` never degrade into comparison operators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnotationArg {
    Expr(Expr),
    /// A spread argument such as `...[1, 2]` in a macro annotation.
    Spread(Expr),
    Type(TypeNode),
}

impl AnnotationArg {
    pub fn span(&self) -> Span {
        match self {
            Self::Expr(expr) | Self::Spread(expr) => expr.span,
            Self::Type(ty) => ty.span,
        }
    }

    pub fn as_expr(&self) -> Option<&Expr> {
        match self {
            Self::Expr(expr) | Self::Spread(expr) => Some(expr),
            Self::Type(_) => None,
        }
    }

    pub fn as_type(&self) -> Option<&TypeNode> {
        match self {
            Self::Expr(_) | Self::Spread(_) => None,
            Self::Type(ty) => Some(ty),
        }
    }

    pub fn is_spread(&self) -> bool {
        matches!(self, Self::Spread(_))
    }
}

/// A generic type parameter with an optional constraint and default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeParameter {
    pub name: Ident,
    /// Whether this parameter introduces an escaping effect row (`<T with E>`).
    pub is_effect_row: bool,
    pub constraint: Option<TypeNode>,
    pub default: Option<TypeNode>,
    pub span: Span,
}

/// Visibility modifier on class members and constructor parameters.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AccessModifier {
    Public,
    Protected,
    Private,
}

/// A function, method, constructor, or tagged-enum parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub annotations: Vec<Annotation>,
    pub access: Option<AccessModifier>,
    pub is_readonly: bool,
    pub is_rest: bool,
    pub pattern: BindingPattern,
    pub is_optional: bool,
    pub ty: Option<TypeNode>,
    pub default: Option<Expr>,
    pub span: Span,
}

/// An interpolated `${ ... }` segment in a template or quote expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interpolation {
    pub expr: Expr,
    pub is_spread: bool,
    pub span: Span,
}
