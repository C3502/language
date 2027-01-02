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
mod try_check;
mod vars;

pub(crate) use vars::block_returns;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    Annotation, BlockStmt, Declaration, Expr, ExprKind, Parameter, Statement, StmtKind, TypeNode,
    TypeParameter,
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
    /// Trailing `with E` clause of the declaration whose body is checked.
    with_effects: &'a [TypeNode],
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
        self.check_capability_statement_annotations(statement);
        let (target, annotations) = statement_macro_target(statement);
        self.check_macro_annotations(target, annotations);
        match &statement.kind {
            StmtKind::Block(block) => self.check_block(block),
            StmtKind::Variable(variable) => {
                self.check_variable_statement(variable, &statement.annotations)
            }
            StmtKind::TypeAlias(_) => {}
            StmtKind::If(if_stmt) => self.check_if_statement(if_stmt),
            StmtKind::While(stmt) => self.check_pretest_loop(
                &stmt.body,
                stmt.label.as_ref(),
                Some(&stmt.condition),
                None,
            ),
            StmtKind::DoWhile(stmt) => self.check_do_while_statement(stmt),
            StmtKind::For(for_stmt) => self.check_for_statement(for_stmt),
            StmtKind::ForIn(for_in) => self.check_for_in_statement(for_in),
            StmtKind::ForOf(for_of) => self.check_for_of_statement(for_of),
            StmtKind::Return(return_stmt) => self.check_return_statement(return_stmt),
            StmtKind::Break(_) | StmtKind::Continue(_) => {}
            StmtKind::Try(try_stmt) => self.check_try_statement(try_stmt),
            StmtKind::Throw(throw_stmt) => self.check_throw_statement(throw_stmt),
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

fn declaration_annotations(declaration: &Declaration) -> &[Annotation] {
    match declaration {
        Declaration::Class(declaration) => &declaration.annotations,
        Declaration::Interface(declaration) => &declaration.annotations,
        Declaration::Effect(declaration) => &declaration.annotations,
        Declaration::Enum(declaration) => &declaration.annotations,
        Declaration::TypeBlock(declaration) => &declaration.annotations,
        Declaration::Function(declaration) => &declaration.annotations,
        Declaration::Namespace(declaration) => &declaration.annotations,
        Declaration::Annotation(declaration) => &declaration.annotations,
        Declaration::Macro(declaration) => &declaration.annotations,
        Declaration::DeclareGlobal(_) => &[],
    }
}

fn statement_macro_target(statement: &Statement) -> (&'static str, &[Annotation]) {
    match &statement.kind {
        StmtKind::Block(_) => ("BlockStatement", &statement.annotations),
        StmtKind::Variable(_) => ("VariableStatement", &statement.annotations),
        StmtKind::TypeAlias(_) => ("TypeStatement", &statement.annotations),
        StmtKind::If(_) => ("IfStatement", &statement.annotations),
        StmtKind::While(_) => ("WhileStatement", &statement.annotations),
        StmtKind::DoWhile(_) => ("DoWhileStatement", &statement.annotations),
        StmtKind::For(_) => ("ForStatement", &statement.annotations),
        StmtKind::ForIn(_) => ("ForInStatement", &statement.annotations),
        StmtKind::ForOf(_) => ("ForOfStatement", &statement.annotations),
        StmtKind::Return(_) => ("ReturnStatement", &statement.annotations),
        StmtKind::Break(_) => ("BreakStatement", &statement.annotations),
        StmtKind::Continue(_) => ("ContinueStatement", &statement.annotations),
        StmtKind::Try(_) => ("TryStatement", &statement.annotations),
        StmtKind::Throw(_) => ("ThrowStatement", &statement.annotations),
        StmtKind::Expr { .. } => ("ExpressionStatement", &statement.annotations),
        StmtKind::Decl(declaration) => {
            let target = match declaration.as_ref() {
                Declaration::Class(_) => "ClassDeclaration",
                Declaration::Interface(_) => "InterfaceDeclaration",
                Declaration::Effect(_) => "EffectDeclaration",
                Declaration::Enum(_) => "EnumDeclaration",
                Declaration::TypeBlock(_) => "TypeDeclaration",
                Declaration::Function(_) => "FunctionDeclaration",
                Declaration::Namespace(_) => "NamespaceDeclaration",
                Declaration::Annotation(_) => "AnnotationDeclaration",
                Declaration::Macro(_) => "MacroDeclaration",
                Declaration::DeclareGlobal(_) => "DeclareGlobalDeclaration",
            };
            (target, declaration_annotations(declaration))
        }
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
