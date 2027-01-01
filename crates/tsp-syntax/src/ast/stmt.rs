//! Statement AST nodes (grammar.ebnf 4.5).
//!
//! Statements carry leading macro annotations and a stable [`NodeId`]. Loop
//! labels live directly on the five loop statement nodes; there is no separate
//! labeled statement form.

use super::decl::Declaration;
use super::expr::Expr;
use super::pattern::{BindingPattern, Pattern};
use super::ty::{TypeNode, TypeReference};
use super::{Annotation, Ident, NodeId, TypeParameter};
use tsp_diagnostics::Span;

/// A statement with leading annotations, identity, and span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub id: NodeId,
    pub annotations: Vec<Annotation>,
    pub kind: StmtKind,
    pub span: Span,
}

/// Every statement form in grammar.ebnf 4.5.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StmtKind {
    Block(BlockStmt),
    Variable(VariableStmt),
    TypeAlias(TypeAliasStmt),
    If(IfStmt),
    While(WhileStmt),
    DoWhile(DoWhileStmt),
    For(ForStmt),
    ForIn(ForInStmt),
    ForOf(ForOfStmt),
    Return(ReturnStmt),
    Throw(ThrowStmt),
    Break(BreakStmt),
    Continue(ContinueStmt),
    Try(TryStmt),
    /// Expression statement. `has_semicolon` records whether the source
    /// explicitly terminated the expression with `;`; a missing semicolon
    /// (auto-inserted) keeps the expression as a block's tail value.
    Expr {
        expr: Expr,
        has_semicolon: bool,
    },
    Decl(Box<Declaration>),
}

/// `{ Statement* }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockStmt {
    pub statements: Vec<Statement>,
    pub span: Span,
}

/// Declaration keyword of a variable statement.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum VariableKind {
    Let,
    Const,
    Using,
}

/// `export? await? (let | const | using) BindingPattern ...`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableStmt {
    pub is_export: bool,
    pub is_await: bool,
    pub kind: VariableKind,
    pub pattern: BindingPattern,
    pub ty: Option<Box<TypeNode>>,
    pub default: Option<Box<Expr>>,
    pub span: Span,
}

/// `export? type Identifier TypeParameters? = TypeNode`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeAliasStmt {
    pub is_export: bool,
    pub name: Ident,
    pub type_params: Vec<TypeParameter>,
    pub ty: TypeNode,
    pub span: Span,
}

/// `if ( Expression ) Statement ( else Statement )?`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IfStmt {
    pub condition: Expr,
    pub then_branch: Box<Statement>,
    pub else_branch: Option<Box<Statement>>,
    pub span: Span,
}

/// `label? while ( Expression ) Statement`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhileStmt {
    pub label: Option<Ident>,
    pub condition: Expr,
    pub body: Box<Statement>,
    pub span: Span,
}

/// `label? do Statement while ( Expression ) EOS`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoWhileStmt {
    pub label: Option<Ident>,
    pub body: Box<Statement>,
    pub condition: Expr,
    pub span: Span,
}

/// `label? for ( ForTarget? ; Expression? ; Expression? ) Statement`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForStmt {
    pub label: Option<Ident>,
    pub init: Option<Box<ForTarget>>,
    pub condition: Option<Box<Expr>>,
    pub update: Option<Box<Expr>>,
    pub body: Box<Statement>,
    pub span: Span,
}

/// A for-header target: variable declaration or expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForTarget {
    Variable(VariableDeclaration),
    Expr(Expr),
}

/// A variable declaration without `export` or a trailing EOS.
///
/// `is_await` records the `await` of an `await using` declaration; it is
/// always `false` for `let` and `const`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableDeclaration {
    pub is_await: bool,
    pub kind: VariableKind,
    pub pattern: BindingPattern,
    pub ty: Option<Box<TypeNode>>,
    pub default: Option<Box<Expr>>,
    pub span: Span,
}

/// `label? for ( ForTarget in Expression ) Statement`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForInStmt {
    pub label: Option<Ident>,
    pub target: Box<ForTarget>,
    pub iterable: Box<Expr>,
    pub body: Box<Statement>,
    pub span: Span,
}

/// `label? for await? ( ForTarget of Expression ) Statement`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForOfStmt {
    pub label: Option<Ident>,
    pub is_await: bool,
    pub target: Box<ForTarget>,
    pub iterable: Box<Expr>,
    pub body: Box<Statement>,
    pub span: Span,
}

/// `return ( Expression | TypeNode )? EOS`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReturnStmt {
    pub value: Option<ReturnValue>,
    pub span: Span,
}

/// The value of a `return`: runtime expression or type-level type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReturnValue {
    Expr(Expr),
    Type(TypeNode),
}

/// `throw Expression EOS`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThrowStmt {
    pub value: Expr,
    pub span: Span,
}

/// `break Identifier? EOS`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakStmt {
    pub label: Option<Ident>,
    pub span: Span,
}

/// `continue Identifier? EOS`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContinueStmt {
    pub label: Option<Ident>,
    pub span: Span,
}

/// `try BlockStatement ( CatchClause+ ( finally BlockStatement )? | finally BlockStatement )`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TryStmt {
    pub body: BlockStmt,
    pub catches: Vec<CatchClause>,
    pub finally: Option<BlockStmt>,
    pub span: Span,
}

/// `catch ( CatchBinding )? ( if ( Expression ) )? BlockStatement`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatchClause {
    pub binding: Option<CatchBinding>,
    pub guard: Option<Expr>,
    pub body: BlockStmt,
    pub span: Span,
}

impl CatchClause {
    /// The ordinary error pattern binding, when this clause is a value catch.
    pub fn pattern(&self) -> Option<&Pattern> {
        match &self.binding {
            Some(CatchBinding::Pattern(pattern)) => Some(pattern),
            _ => None,
        }
    }

    /// The control-flow effect pattern, when this clause is an effect catch.
    pub fn effect(&self) -> Option<&EffectCatchPattern> {
        match &self.binding {
            Some(CatchBinding::Effect(effect)) => Some(effect),
            _ => None,
        }
    }
}

/// The binding of a catch clause: an ordinary error/exception pattern or a
/// dual-parameter control-flow effect handler pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatchBinding {
    Pattern(Pattern),
    Effect(EffectCatchPattern),
}

/// `TypeReference "." Identifier "(" [ Pattern { "," Pattern } ] ")" "," Identifier`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectCatchPattern {
    pub effect_type: TypeReference,
    pub operation: Ident,
    pub args: Vec<Pattern>,
    pub resume: Ident,
    pub span: Span,
}
