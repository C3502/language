//! Expression AST nodes (grammar.ebnf 4.6).
//!
//! Expressions form a precedence-free tree: the parser encodes precedence in
//! nesting, and this layer stores only node shape, operators, and spans.
//! Literals keep raw source text instead of decoded values so the tree stays
//! fully comparable with `Eq`.

use super::pattern::Pattern;
use super::stmt::{BlockStmt, CatchClause};
use super::ty::TypeNode;
use super::{Ident, Interpolation, NodeId, Parameter, TypeParameter};
use tsp_diagnostics::Span;

/// An expression with a stable identity and source span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expr {
    pub id: NodeId,
    pub kind: ExprKind,
    pub span: Span,
}

/// Every expression form in grammar.ebnf 4.6.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprKind {
    Literal(Literal),
    Ident(Ident),
    This,
    Super,
    Paren(Box<Expr>),
    Array(Vec<Option<ArrayElement>>),
    Template(TemplateExpr),
    Unary {
        op: UnaryOp,
        operand: Box<Expr>,
    },
    Update {
        op: UpdateOp,
        prefix: bool,
        operand: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Assign {
        op: AssignOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Conditional {
        condition: Box<Expr>,
        then_branch: Box<Expr>,
        else_branch: Box<Expr>,
    },
    InstanceOf {
        expr: Box<Expr>,
        ty: TypeNode,
    },
    As {
        expr: Box<Expr>,
        ty: TypeNode,
    },
    Await(Box<Expr>),
    Yield {
        delegate: bool,
        value: Option<YieldValue>,
    },
    Member {
        object: Box<Expr>,
        property: Ident,
        optional: bool,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
        optional: bool,
    },
    Call {
        callee: Box<Expr>,
        is_new: bool,
        is_optional: bool,
        type_args: Vec<TypeNode>,
        /// Escaping effect-row arguments introduced after `with` inside `<...>`.
        effect_args: Vec<TypeNode>,
        args: Vec<Argument>,
        trailing_closure: Option<BlockStmt>,
    },
    ArrowFunction(ArrowFnExpr),
    GeneratorFunction(GeneratorFnExpr),
    Match(MatchExpr),
    Try(TryExpr),
    Import(String),
    Quote(QuoteExpr),
}

/// A literal with its raw source spelling and span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Literal {
    pub kind: LiteralKind,
    pub span: Span,
}

/// Literal categories; numeric, string, and regexp payloads are raw text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiteralKind {
    Int(String),
    Float(String),
    String(String),
    Boolean(bool),
    RegExp { pattern: String, flags: String },
    Null,
    Undefined,
}

/// A call argument, optionally spread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argument {
    pub is_spread: bool,
    pub expr: Expr,
    pub span: Span,
}

/// An array literal element, optionally spread; `None` in `Vec` is a hole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrayElement {
    pub is_spread: bool,
    pub expr: Expr,
    pub span: Span,
}

/// A template literal, optionally tagged with a callee and type arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateExpr {
    pub tag: Option<Box<Expr>>,
    pub type_args: Vec<TypeNode>,
    pub parts: Vec<TemplatePart>,
    pub span: Span,
}

/// A template segment: raw characters or an interpolation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplatePart {
    Raw(Span),
    Interpolation(Interpolation),
}

/// `yield` / `yield*` payload: runtime expression or type-level type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YieldValue {
    Expr(Box<Expr>),
    /// Reserved for a type-level `yield` payload in expression position.
    ///
    /// The parser currently only produces `Expr`: type-level `yield`s inside
    /// type match blocks use `TypeMatchBlockItem::Yield` instead. This variant
    /// is kept so type-aware consumers (sema, IR, LSP) can already handle it
    /// without a future AST break.
    Type(TypeNode),
}

/// Binary operators (all precedence layers except `instanceof` / `as`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Equal,
    NotEqual,
    StrictEqual,
    StrictNotEqual,
    LessThan,
    LessThanOrEqual,
    GreaterThan,
    GreaterThanOrEqual,
    ShiftLeft,
    ShiftRight,
    ShiftRightUnsigned,
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Exponent,
    BitwiseAnd,
    BitwiseOr,
    BitwiseXor,
    LogicalAnd,
    LogicalOr,
    NullishCoalescing,
}

/// Prefix unary operators (prefix `++`/`--` use [`UpdateOp`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Plus,
    Minus,
    Not,
    BitwiseNot,
}

/// Increment/decrement operators.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum UpdateOp {
    Increment,
    Decrement,
}

/// Assignment operators.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AssignOp {
    Assign,
    AddAssign,
    SubtractAssign,
    MultiplyAssign,
    DivideAssign,
    RemainderAssign,
    ExponentAssign,
    ShiftLeftAssign,
    ShiftRightAssign,
    ShiftRightUnsignedAssign,
    BitwiseAndAssign,
    BitwiseOrAssign,
    BitwiseXorAssign,
    LogicalAndAssign,
    LogicalOrAssign,
    NullishAssign,
}

/// An arrow function expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrowFnExpr {
    pub is_async: bool,
    pub params: ArrowFnParams,
    pub return_type: Option<Box<TypeNode>>,
    /// Escaping effect row declared after the return type (`(): R with E`).
    pub with_effects: Vec<TypeNode>,
    pub body: ArrowBody,
    pub span: Span,
}

/// Arrow parameters: a single identifier or a full parameter list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrowFnParams {
    Ident(Ident),
    List {
        type_params: Vec<TypeParameter>,
        params: Vec<Parameter>,
    },
}

/// Arrow body: block or expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrowBody {
    Block(BlockStmt),
    Expr(Box<Expr>),
}

/// `async? function* TypeParameters? ParameterList (: TypeNode)? BlockStatement`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratorFnExpr {
    pub is_async: bool,
    pub type_params: Vec<TypeParameter>,
    pub params: Vec<Parameter>,
    pub return_type: Option<Box<TypeNode>>,
    pub body: BlockStmt,
    pub span: Span,
}

/// `match ( Expression ) { MatchArm* }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchExpr {
    pub scrutinee: Box<Expr>,
    pub arms: Vec<MatchArm>,
    pub span: Span,
}

/// One match arm: pattern, optional guard, and body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Box<Expr>>,
    pub body: MatchArmBody,
    pub span: Span,
}

/// A match arm body: block or expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchArmBody {
    Block(BlockStmt),
    Expr(Box<Expr>),
}

/// `try BlockStatement ( CatchClause+ ( finally BlockStatement )? | finally BlockStatement )`
/// in expression position. The try block and every catch block yield their
/// trailing expression; `finally` only contributes cleanup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TryExpr {
    pub body: BlockStmt,
    pub catches: Vec<CatchClause>,
    pub finally: Option<BlockStmt>,
    pub span: Span,
}

/// Alias matching the specification's `TryExpression` naming.
pub type TryExpression = TryExpr;

/// `quote { ... }` expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteExpr {
    pub parts: Vec<QuotePart>,
    pub span: Span,
}

/// A quote segment: raw syntax or an interpolation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuotePart {
    Raw(Span),
    Interpolation(Interpolation),
}
