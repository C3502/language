//! Type syntax AST nodes (grammar.ebnf 4.7).
//!
//! Covers type operators, references, tuples, literal and keyword types,
//! type queries, `infer`, type-level `match`, and type computation blocks.

use super::stmt::{ReturnStmt, TypeAliasStmt};
use super::{Annotation, Ident, NodeId, Parameter, QualifiedName, TypeParameter};
use tsp_diagnostics::Span;

/// A type node with a stable identity and source span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeNode {
    pub id: NodeId,
    pub kind: TypeKind,
    pub span: Span,
}

/// Every type form in grammar.ebnf 4.7.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeKind {
    Conditional {
        check: Box<TypeNode>,
        extends: Box<TypeNode>,
        true_type: Box<TypeNode>,
        false_type: Box<TypeNode>,
    },
    Union(Vec<TypeNode>),
    Intersection(Vec<TypeNode>),
    Readonly(Box<TypeNode>),
    Array(Box<TypeNode>),
    IndexedAccess {
        object: Box<TypeNode>,
        index: Box<TypeNode>,
    },
    Reference(TypeReference),
    Tuple(Vec<TupleElement>),
    Literal(LiteralType),
    Keyword(KeywordType),
    TypeQuery(TypeQuery),
    Infer {
        name: Ident,
        constraint: Option<Box<TypeNode>>,
    },
    /// `{ Annotation } ( TypeParameters? ParameterList ) => ReturnType`.
    Function(Box<FunctionType>),
    Match(TypeMatch),
    Paren(Box<TypeNode>),
}

/// A function type `(param: Type, ...) => ReturnType` with optional prefix
/// annotations such as `@Throws(E)` or `@Inject(...)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionType {
    pub annotations: Vec<Annotation>,
    pub type_params: Vec<TypeParameter>,
    pub params: Vec<Parameter>,
    pub return_type: Box<TypeNode>,
    pub span: Span,
}

/// A named type reference with optional type arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeReference {
    pub name: QualifiedName,
    pub type_args: Vec<TypeNode>,
    pub span: Span,
}

/// One element of a tuple type, optionally rest and/or labeled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TupleElement {
    pub is_rest: bool,
    pub label: Option<Ident>,
    pub ty: TypeNode,
    pub span: Span,
}

/// Literal types: numbers (optionally negated), strings, booleans, null, undefined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiteralType {
    Int {
        negative: bool,
        raw: String,
        span: Span,
    },
    Float {
        negative: bool,
        raw: String,
        span: Span,
    },
    String {
        raw: String,
        span: Span,
    },
    Boolean {
        value: bool,
        span: Span,
    },
    Null(Span),
    Undefined(Span),
}

/// Keyword types: `unknown`, `never`, `void`, `this`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum KeywordType {
    Unknown,
    Never,
    Void,
    This,
}

/// `typeof` type query over a qualified name or `import("...")`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeQuery {
    QualifiedName(QualifiedName),
    Import(String),
}

/// Type-level `match (TypeNode) { ... }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeMatch {
    pub scrutinee: Box<TypeNode>,
    pub arms: Vec<TypeMatchArm>,
    pub span: Span,
}

/// One arm of a type-level match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeMatchArm {
    pub pattern: TypeMatchPattern,
    pub body: TypeMatchArmBody,
    pub span: Span,
}

/// A type match pattern: wildcard `_` or a type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeMatchPattern {
    Wildcard(Span),
    Type(TypeNode),
}

/// The result of a type match arm: a type or a block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeMatchArmBody {
    Type(TypeNode),
    Block(TypeMatchBlock),
}

/// A `{ ... }` block inside a type match arm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeMatchBlock {
    pub items: Vec<TypeMatchBlockItem>,
    pub tail: Option<Box<TypeNode>>,
    pub span: Span,
}

/// Items allowed inside a type match block, including `yield TypeNode`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeMatchBlockItem {
    TypeAlias(TypeAliasStmt),
    Return(ReturnStmt),
    Match(TypeMatch),
    Yield { ty: TypeNode, span: Span },
}

/// A type computation block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeBlock {
    pub items: Vec<TypeBlockItem>,
    pub span: Span,
}

/// Items allowed inside a type computation block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeBlockItem {
    TypeAlias(TypeAliasStmt),
    Return(ReturnStmt),
    Match(TypeMatch),
}
