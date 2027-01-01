//! Core statement shapes of the desugared IR.
//!
//! Input: control flow and assignment forms produced by `crate::lower`.
//! Output: the ten core [`CoreStmt`] variants consumed by backends and the
//! evaluator, with no surface-only syntax sugar.

use super::*;

#[derive(Clone, Debug)]
pub enum CoreTarget {
    /// Assign to a local slot.
    Local(LocalId),
    /// Assign to a module global.
    Global(GlobalId),
    /// Assign to an object member.
    Member {
        /// Object expression producing the receiver.
        object: CoreExpr,
        /// Member name.
        member: String,
    },
    /// Assign to an indexed element.
    Index {
        /// Object expression producing the container.
        object: CoreExpr,
        /// Index expression.
        index: CoreExpr,
    },
}

/// One desugared statement.
#[derive(Clone, Debug)]
pub enum CoreStmt {
    /// Declares a local binding.
    Let {
        /// Local slot.
        local: LocalId,
        /// Source-level name.
        name: String,
        /// Whether reassignment is allowed.
        mutable: bool,
        /// Declared or inferred type.
        ty: TypeId,
        /// Optional initializer expression.
        init: Option<CoreExpr>,
    },
    /// Performs one assignment.
    Assign {
        /// Assignment target.
        target: CoreTarget,
        /// Value assigned to the target.
        value: CoreExpr,
    },
    /// Evaluates an expression for its effect.
    Expr(CoreExpr),
    /// Executes a nested statement block.
    Block(Vec<CoreStmt>),
    /// Conditional branch.
    If {
        /// Boolean condition.
        cond: CoreExpr,
        /// Statements executed when the condition is truthy.
        then_branch: Vec<CoreStmt>,
        /// Statements executed otherwise.
        else_branch: Vec<CoreStmt>,
    },
    /// Unified C-style loop; `cond == None` means an unconditional loop.
    Loop {
        /// Loop identity for `break` / `continue`.
        id: LoopId,
        /// Condition checked before each iteration.
        cond: Option<CoreExpr>,
        /// Loop body.
        body: Vec<CoreStmt>,
        /// Step statements run after a normal or `continue` iteration.
        step: Vec<CoreStmt>,
    },
    /// Exits a loop, optionally targeting a specific loop identity.
    Break(Option<LoopId>),
    /// Continues a loop, optionally targeting a specific loop identity.
    Continue(Option<LoopId>),
    /// Single-catch exception boundary (`finally` always runs).
    Try {
        /// Protected statements.
        body: Vec<CoreStmt>,
        /// Optional catch binding local and display name.
        catch_local: Option<(LocalId, String)>,
        /// Statements executed when a trap is caught.
        catch_body: Vec<CoreStmt>,
        /// Statements executed on every exit path.
        finally_body: Vec<CoreStmt>,
        /// Whether `finally_body` releases `using` resources. A disposal
        /// failure overrides an earlier pending error by chaining it through
        /// `Error.cause`; an ordinary `finally` throw simply overrides it.
        disposal: bool,
    },
    /// Returns from the enclosing function with an optional value.
    Return(Option<CoreExpr>),
    /// Rethrows a language-level error value.
    Throw(CoreExpr),
    /// Aborts evaluation with a trap message.
    Trap {
        /// Human-readable trap reason.
        message: String,
        /// Source location that caused the trap.
        span: Span,
    },
}
