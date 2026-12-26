//! Statement and declaration-body checking.
//!
//! Statement checking is split by concern:
//! - [`loops`]: Boolean conditions, conditionals, loops, `return`, and `try`;
//! - [`vars`]: variable declarations, binding patterns, and return-path tests;
//! - [`decls`]: declarations, function bodies, and declaration symbol lookup;
//! - [`class`]: class and interface declaration checking.

mod class;
mod constructor_flow;
mod decls;
mod loops;
mod vars;

pub(crate) use vars::block_returns;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    BlockStmt, Expr, ExprKind, Parameter, Statement, StmtKind, TypeNode, TypeParameter,
};

use super::{ClassContext, TypeChecker};
use crate::symbol::ScopeId;
use crate::ty::arena::TypeId;

/// The body of a function-like declaration together with the context needed
/// to lower its signature and check its statements.
struct BodySpec<'a> {
    type_params: &'a [TypeParameter],
    params: &'a [Parameter],
    return_type: Option<&'a TypeNode>,
    body: &'a BlockStmt,
    is_async: bool,
    is_constructor: bool,
    /// Overrides return inference for constructors and setters.
    fixed_body_return: Option<TypeId>,
    base_scope: ScopeId,
    class_context: Option<ClassContext>,
    is_generator: bool,
    declared_span: Option<Span>,
}

impl<'a> TypeChecker<'a> {
    // ------------------------------------------------------------------
    // Blocks and statements
    // ------------------------------------------------------------------

    /// Checks a block in a fresh local-variable frame.
    pub(crate) fn check_block(&mut self, block: &BlockStmt) {
        self.push_locals();
        for statement in &block.statements {
            self.check_statement(statement);
        }
        self.pop_locals();
    }

    /// Checks every statement in `block`, treating a trailing expression
    /// statement as an implicit return value for arrow bodies and trailing
    /// closures.
    pub(crate) fn check_block_with_tail(
        &mut self,
        block: &BlockStmt,
        expected_tail: Option<TypeId>,
    ) -> Option<TypeId> {
        self.push_locals();
        let Some((last, rest)) = block.statements.split_last() else {
            self.pop_locals();
            return None;
        };
        for statement in rest {
            self.check_statement(statement);
        }
        let tail = if let StmtKind::Expr {
            expr,
            has_semicolon: false,
        } = &last.kind
        {
            Some(self.check_expr(expr, expected_tail))
        } else {
            self.check_statement(last);
            None
        };
        self.pop_locals();
        tail
    }

    /// Checks one statement.
    pub(crate) fn check_statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StmtKind::Block(block) => self.check_block(block),
            StmtKind::Variable(variable) => self.check_variable_statement(variable),
            StmtKind::TypeAlias(_) => {}
            StmtKind::If(if_stmt) => self.check_if_statement(if_stmt),
            StmtKind::While(while_stmt) => {
                let (facts, _) = self.check_condition(&while_stmt.condition);
                let before = self.initialized_snapshot();
                let narrow_before = self.narrowed_snapshot();
                let mutations_before = self.narrowing_mutations.clone();
                self.apply_narrowed(&facts);
                self.check_scoped_statement(&while_stmt.body);
                self.restore_initialized(&before);
                let mutated: Vec<_> = self
                    .narrowing_mutations
                    .difference(&mutations_before)
                    .copied()
                    .collect();
                self.restore_narrowed(&narrow_before);
                self.narrowing_mutations = mutations_before
                    .into_iter()
                    .chain(mutated.iter().copied())
                    .collect();
                for symbol in mutated {
                    self.narrowed_types.remove(&symbol);
                }
            }
            StmtKind::DoWhile(do_while) => {
                self.check_scoped_statement(&do_while.body);
                let _ = self.check_condition(&do_while.condition);
            }
            StmtKind::For(for_stmt) => self.check_for_statement(for_stmt),
            StmtKind::ForIn(for_in) => self.check_for_in_statement(for_in),
            StmtKind::ForOf(for_of) => self.check_for_of_statement(for_of),
            StmtKind::Return(return_stmt) => self.check_return_statement(return_stmt),
            StmtKind::Break(_) | StmtKind::Continue(_) => {}
            StmtKind::Try(try_stmt) => self.check_try_statement(try_stmt),
            StmtKind::Expr { expr, .. } => {
                self.synth_expr(expr);
            }
            StmtKind::Decl(declaration) => self.check_declaration(declaration),
        }
    }

    /// Checks a branch or loop body in its own local frame so declarations
    /// inside a non-block body do not leak into the enclosing scope.
    fn check_scoped_statement(&mut self, statement: &Statement) {
        self.push_locals();
        self.check_statement(statement);
        self.pop_locals();
    }
}

/// Returns whether `expr` syntactically names an assignable location.
///
/// Non-lvalue expressions (calls, literals, operator results) are allowed as
/// `for` initializers for their side effects and must not be flagged as
/// immutable assignments.
pub(super) fn is_lvalue_shaped(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Paren(inner) => is_lvalue_shaped(inner),
        ExprKind::Ident(_) | ExprKind::Member { .. } | ExprKind::Index { .. } => true,
        _ => false,
    }
}
