//! Statements and control flow (grammar.ebnf 4.5).
//!
//! Parses blocks, variable and type statements, `if`, the five loop forms
//! (with labels only on loops), `return`, `break`, `continue`, `try`/`catch`/
//! `finally`, and expression statements. Declarations are delegated to
//! `decl.rs`; type-level returns are provided for `ty.rs`.

use tsp_diagnostics::Span;

use super::Parser;
use crate::ast::{
    Annotation, BindingPattern, BlockStmt, BreakStmt, CatchBinding, CatchClause, ContinueStmt,
    DoWhileStmt, EffectCatchPattern, Expr, ForInStmt, ForOfStmt, ForStmt, ForTarget, Ident, IfStmt,
    QualifiedName, ReturnStmt, ReturnValue, Statement, StmtKind, ThrowStmt, TryStmt, TypeNode,
    TypeReference, VariableDeclaration, VariableKind, VariableStmt, WhileStmt,
};
use crate::token::{Keyword, TokenKind};

/// The binding pattern, optional type annotation, optional initializer, and
/// end offset shared by variable statements and `for`-header declarations.
struct VariableBinding {
    pattern: BindingPattern,
    ty: Option<Box<TypeNode>>,
    default: Option<Box<Expr>>,
    end: u32,
}

impl Parser<'_> {
    pub(super) fn parse_statement(&mut self) -> Statement {
        let annotations = self.parse_annotations();
        self.parse_statement_with_annotations(annotations)
    }

    pub(super) fn parse_statement_with_annotations(
        &mut self,
        annotations: Vec<Annotation>,
    ) -> Statement {
        let Some(_guard) = self.enter_nesting() else {
            let span = self.current().span;
            return self.finish_statement(
                annotations,
                StmtKind::Block(BlockStmt {
                    statements: Vec::new(),
                    span,
                }),
                span.start,
            );
        };
        let start = annotations
            .first()
            .map_or(self.current().span.start, |annotation| {
                annotation.span.start
            });

        if self.at(TokenKind::LeftBrace) {
            let block = self.parse_block_statement();
            return self.finish_statement(annotations, StmtKind::Block(block), start);
        }
        if self.at(TokenKind::LeftBrace) {
            let block = self.parse_block_statement();
            return self.finish_statement(annotations, StmtKind::Block(block), start);
        }
        if self.at_declaration_statement() {
            return self.parse_declaration_statement(annotations, start);
        }
        if self.at_control_flow_statement() {
            return self.parse_control_flow_statement(annotations, start);
        }
        self.parse_expression_statement(annotations, start)
    }

    /// Whether the current token begins a declaration or variable statement.
    fn at_declaration_statement(&mut self) -> bool {
        self.at_keyword(Keyword::Export)
            || self.at_keyword(Keyword::Declare)
            || self.at_keyword(Keyword::Let)
            || self.at_keyword(Keyword::Const)
            || self.at_keyword(Keyword::Using)
            || (self.at_keyword(Keyword::Await)
                && self.peek_kind(1) == TokenKind::Keyword(Keyword::Using))
            || (self.at_keyword(Keyword::Type) && self.looks_like_type_declaration())
            || self.at_declaration_start()
            || self.at_deleted_var_declaration()
            || (self.at_identifier()
                && self.current_ident_text() == Some("switch")
                && self.peek_kind(1) == TokenKind::LeftParen)
            || (self.at_identifier() && self.current_ident_text() == Some("case"))
    }

    /// Whether the current token begins a control-flow statement.
    fn at_control_flow_statement(&self) -> bool {
        self.at_keyword(Keyword::If)
            || self.at_keyword(Keyword::While)
            || self.at_keyword(Keyword::Do)
            || self.at_keyword(Keyword::For)
            || (self.at_identifier() && self.peek_kind(1) == TokenKind::Colon)
            || self.at_keyword(Keyword::Return)
            || self.at_keyword(Keyword::Break)
            || self.at_keyword(Keyword::Continue)
            || self.at_keyword(Keyword::Throw)
            || self.at_keyword(Keyword::Try)
    }

    /// Declarations, variable statements, and removed declaration forms.
    ///
    /// Split out of `parse_statement_with_annotations` so the recursive block
    /// path only keeps that function's small dispatcher frame on the stack.
    #[inline(never)]
    fn parse_declaration_statement(
        &mut self,
        annotations: Vec<Annotation>,
        start: u32,
    ) -> Statement {
        if self.at_keyword(Keyword::Export) {
            self.bump();
            return self.parse_exported_statement(annotations, start);
        }
        if self.at_keyword(Keyword::Declare) {
            if self.peek_kind(1) == TokenKind::Keyword(Keyword::Global) {
                let declaration = self.parse_declare_global_declaration(start);
                return self.finish_statement(
                    annotations,
                    StmtKind::Decl(Box::new(declaration)),
                    start,
                );
            }
            self.error(
                self.current().span,
                "`declare` is only allowed before `global` in this grammar",
            );
            self.bump();
            return self.parse_statement_with_annotations(annotations);
        }
        if self.at_keyword(Keyword::Let)
            || self.at_keyword(Keyword::Const)
            || self.at_keyword(Keyword::Using)
        {
            return self.parse_variable_statement(annotations, false, false, start);
        }
        if self.at_keyword(Keyword::Await)
            && self.peek_kind(1) == TokenKind::Keyword(Keyword::Using)
        {
            return self.parse_variable_statement(annotations, false, true, start);
        }
        if self.at_keyword(Keyword::Type) && self.looks_like_type_declaration() {
            return self.parse_type_declaration_or_statement(annotations, false, start);
        }
        if self.at_declaration_start() {
            let declaration = self.parse_declaration(annotations, start);
            return self.wrap_declaration(declaration, start);
        }
        if self.at_deleted_var_declaration() {
            self.error(
                self.current().span,
                "`var` declarations were removed; use `let` or `const`",
            );
            self.bump();
            return self.parse_variable_statement_after_kind(
                VariableKind::Let,
                annotations,
                false,
                false,
                start,
            );
        }
        if self.at_identifier()
            && self.current_ident_text() == Some("switch")
            && self.peek_kind(1) == TokenKind::LeftParen
        {
            let token = self.bump();
            self.error(token.span, "`switch` statements were removed; use `match`");
            if self.at(TokenKind::LeftParen) {
                self.skip_balanced_parens();
            }
            if self.at(TokenKind::LeftBrace) {
                self.skip_balanced_braces();
            }
            return self.error_statement(annotations, start);
        }
        if self.at_identifier() && self.current_ident_text() == Some("case") {
            let token = self.current();
            self.error(
                token.span,
                "`case` clauses are only valid inside `switch`, which was removed from TSP",
            );
            self.recover_to_statement();
            return self.error_statement(annotations, start);
        }
        self.parse_expression_statement(annotations, start)
    }

    /// `if`, loops, labels, jumps, `throw`, and `try`.
    #[inline(never)]
    fn parse_control_flow_statement(
        &mut self,
        annotations: Vec<Annotation>,
        start: u32,
    ) -> Statement {
        if self.at_keyword(Keyword::If) {
            let statement = self.parse_if_statement(start);
            return self.attach_annotations(statement, annotations);
        }
        if self.at_keyword(Keyword::While)
            || self.at_keyword(Keyword::Do)
            || self.at_keyword(Keyword::For)
        {
            return self.parse_iteration_statement(None, annotations, start);
        }
        if self.at_identifier() && self.peek_kind(1) == TokenKind::Colon {
            let label = self.expect_identifier("before label colon");
            self.bump();
            if self.at_keyword(Keyword::While)
                || self.at_keyword(Keyword::Do)
                || self.at_keyword(Keyword::For)
            {
                return self.parse_iteration_statement(Some(label.clone()), annotations, start);
            }
            self.error(label.span, "labels are only allowed before loop statements");
            return self.parse_statement_with_annotations(annotations);
        }
        if self.at_keyword(Keyword::Return) {
            let statement = self.parse_return_statement(start);
            return self.attach_annotations(statement, annotations);
        }
        if self.at_keyword(Keyword::Break) {
            let statement = self.parse_break_statement(start);
            return self.attach_annotations(statement, annotations);
        }
        if self.at_keyword(Keyword::Continue) {
            let statement = self.parse_continue_statement(start);
            return self.attach_annotations(statement, annotations);
        }
        if self.at_keyword(Keyword::Throw) {
            let statement = self.parse_throw_statement(start);
            return self.attach_annotations(statement, annotations);
        }
        if self.at_keyword(Keyword::Try) {
            let statement = self.parse_try_statement(start);
            return self.attach_annotations(statement, annotations);
        }
        self.parse_expression_statement(annotations, start)
    }

    /// Expression statements, including the removed `delete` operator form.
    #[inline(never)]
    fn parse_expression_statement(
        &mut self,
        annotations: Vec<Annotation>,
        start: u32,
    ) -> Statement {
        if self.at_deleted_delete_operator() {
            let token = self.bump();
            self.error(token.span, "`delete` operator was removed from TSP");
            let expr = self.parse_assignment_expression();
            let end = expr.span.end;
            let has_semicolon = self.expect_eos();
            let id = self.alloc_id();
            return Statement {
                id,
                annotations,
                kind: StmtKind::Expr {
                    expr,
                    has_semicolon,
                },
                span: Span::new(self.source, start, end),
            };
        }
        let expr = self.parse_expression();
        let end = expr.span.end;
        let has_semicolon = self.expect_eos();
        let id = self.alloc_id();
        Statement {
            id,
            annotations,
            kind: StmtKind::Expr {
                expr,
                has_semicolon,
            },
            span: Span::new(self.source, start, end),
        }
    }

    fn finish_statement(
        &mut self,
        annotations: Vec<Annotation>,
        kind: StmtKind,
        start: u32,
    ) -> Statement {
        let end = self.prev_end().max(start);
        let id = self.alloc_id();
        Statement {
            id,
            annotations,
            kind,
            span: Span::new(self.source, start, end),
        }
    }

    fn attach_annotations(
        &mut self,
        mut statement: Statement,
        annotations: Vec<Annotation>,
    ) -> Statement {
        if statement.annotations.is_empty() {
            statement.annotations = annotations;
        } else {
            let mut merged = annotations;
            merged.extend(statement.annotations);
            statement.annotations = merged;
        }
        if let Some(first) = statement.annotations.first() {
            statement.span = Span::new(self.source, first.span.start, statement.span.end);
        }
        statement
    }

    pub(super) fn parse_block_statement(&mut self) -> BlockStmt {
        let open = self.current();
        if !self.expect(TokenKind::LeftBrace, "`{` to start block") {
            return BlockStmt {
                statements: Vec::new(),
                span: Span::new(self.source, open.span.start, open.span.start),
            };
        }
        let mut statements = Vec::new();
        while !self.at(TokenKind::RightBrace) && !self.at_eof() {
            let before = (self.pos, self.pending_gt);
            statements.push(self.parse_statement());
            if (self.pos, self.pending_gt) == before
                && !self.at(TokenKind::RightBrace)
                && !self.at_eof()
            {
                self.recover_to_statement();
                if (self.pos, self.pending_gt) == before {
                    self.bump();
                }
            }
        }
        self.expect(TokenKind::RightBrace, "`}` to close block");
        let end = self.prev_end().max(open.span.end);
        BlockStmt {
            statements,
            span: Span::new(self.source, open.span.start, end),
        }
    }

    pub(super) fn parse_variable_statement(
        &mut self,
        annotations: Vec<Annotation>,
        is_export: bool,
        is_await: bool,
        start: u32,
    ) -> Statement {
        if is_await {
            self.expect_keyword(Keyword::Await, "`await`");
        }
        let kind = self.parse_variable_kind();
        self.parse_variable_statement_after_kind(kind, annotations, is_export, is_await, start)
    }

    /// Parses the keyword introducing a variable declaration (`let`, `const`,
    /// or `using`), defaulting to `let` after a diagnostic on other tokens.
    fn parse_variable_kind(&mut self) -> VariableKind {
        if self.eat_keyword(Keyword::Let) {
            VariableKind::Let
        } else if self.eat_keyword(Keyword::Const) {
            VariableKind::Const
        } else if self.eat_keyword(Keyword::Using) {
            VariableKind::Using
        } else {
            self.error(self.current().span, "expected `let`, `const`, or `using`");
            VariableKind::Let
        }
    }

    /// Parses the binding pattern, type annotation, and initializer shared by
    /// variable statements and `for`-header variable declarations.
    fn parse_variable_binding(&mut self, kind: VariableKind, start: u32) -> VariableBinding {
        let pattern = self.parse_binding_pattern();
        if kind == VariableKind::Using && matches!(pattern, BindingPattern::Array { .. }) {
            self.error(
                Span::new(self.source, start, self.prev_end().max(start)),
                "`using` does not support destructuring",
            );
        }
        let ty = if self.eat(TokenKind::Colon) {
            Some(Box::new(self.parse_type()))
        } else {
            None
        };
        let default = if self.eat(TokenKind::Assign) {
            Some(Box::new(self.parse_assignment_expression()))
        } else {
            None
        };
        VariableBinding {
            pattern,
            ty,
            default,
            end: self.prev_end().max(start),
        }
    }

    fn parse_variable_statement_after_kind(
        &mut self,
        kind: VariableKind,
        annotations: Vec<Annotation>,
        is_export: bool,
        is_await: bool,
        start: u32,
    ) -> Statement {
        let binding = self.parse_variable_binding(kind, start);
        self.expect_eos();
        let span = Span::new(self.source, start, binding.end);
        let id = self.alloc_id();
        Statement {
            id,
            annotations,
            kind: StmtKind::Variable(VariableStmt {
                is_export,
                is_await,
                kind,
                pattern: binding.pattern,
                ty: binding.ty,
                default: binding.default,
                span,
            }),
            span,
        }
    }

    fn parse_variable_declaration(&mut self, is_await: bool) -> VariableDeclaration {
        let start = self.current().span.start;
        if is_await {
            self.expect_keyword(Keyword::Await, "`await`");
        }
        let kind = self.parse_variable_kind();
        let binding = self.parse_variable_binding(kind, start);
        VariableDeclaration {
            is_await,
            kind,
            pattern: binding.pattern,
            ty: binding.ty,
            default: binding.default,
            span: Span::new(self.source, start, binding.end),
        }
    }

    fn looks_like_type_declaration(&mut self) -> bool {
        let checkpoint = self.checkpoint();
        self.bump();
        let mut result = false;
        if self.at_identifier() {
            self.bump();
            self.parse_type_parameters();
            result = self.at(TokenKind::Assign)
                || self.at(TokenKind::Colon)
                || self.at(TokenKind::LeftBrace);
        }
        self.restore(checkpoint);
        result
    }

    fn parse_if_statement(&mut self, start: u32) -> Statement {
        self.bump();
        self.expect(TokenKind::LeftParen, "`(` after `if`");
        let condition = self.parse_expression();
        self.expect(TokenKind::RightParen, "`)` after `if` condition");
        let then_branch = Box::new(self.parse_statement());
        let else_branch = if self.eat_keyword(Keyword::Else) {
            Some(Box::new(self.parse_statement()))
        } else {
            None
        };
        let end = self.prev_end();
        let span = Span::new(self.source, start, end);
        let id = self.alloc_id();
        Statement {
            id,
            annotations: Vec::new(),
            kind: StmtKind::If(IfStmt {
                condition,
                then_branch,
                else_branch,
                span,
            }),
            span,
        }
    }

    fn parse_iteration_statement(
        &mut self,
        label: Option<Ident>,
        annotations: Vec<Annotation>,
        start: u32,
    ) -> Statement {
        if self.at_keyword(Keyword::While) {
            self.bump();
            self.expect(TokenKind::LeftParen, "`(` after `while`");
            let condition = self.parse_expression();
            self.expect(TokenKind::RightParen, "`)` after `while` condition");
            let body = Box::new(self.parse_statement());
            let end = self.prev_end();
            let span = Span::new(self.source, start, end);
            let id = self.alloc_id();
            return Statement {
                id,
                annotations,
                kind: StmtKind::While(WhileStmt {
                    label,
                    condition,
                    body,
                    span,
                }),
                span,
            };
        }
        if self.at_keyword(Keyword::Do) {
            self.bump();
            let body = Box::new(self.parse_statement());
            self.expect_keyword(Keyword::While, "`while` after `do` body");
            self.expect(TokenKind::LeftParen, "`(` after `while`");
            let condition = self.parse_expression();
            self.expect(TokenKind::RightParen, "`)` after `while` condition");
            let end = self.prev_end();
            self.expect_eos();
            let span = Span::new(self.source, start, end);
            let id = self.alloc_id();
            return Statement {
                id,
                annotations,
                kind: StmtKind::DoWhile(DoWhileStmt {
                    label,
                    body,
                    condition,
                    span,
                }),
                span,
            };
        }
        self.parse_for_statement(label, annotations, start)
    }

    fn reject_loop_initializer(&mut self, target: &ForTarget, message: &'static str) {
        if let ForTarget::Variable(declaration) = target {
            if declaration.default.is_some() {
                self.error(declaration.span, message);
            }
        }
    }

    fn reject_invalid_loop_target(&mut self, target: &ForTarget, kind: &'static str) {
        if let ForTarget::Expr(expr) = target {
            if !super::expr::is_valid_assignment_target(expr) {
                self.error(
                    expr.span,
                    format!(
                        "invalid `for...{kind}` target; expected an identifier, member access, or index access"
                    ),
                );
            }
        }
    }

    fn parse_for_statement(
        &mut self,
        label: Option<Ident>,
        annotations: Vec<Annotation>,
        start: u32,
    ) -> Statement {
        self.bump();
        let is_await = self.eat_keyword(Keyword::Await);
        self.expect(TokenKind::LeftParen, "`(` after `for`");

        let first = if self.at(TokenKind::Semicolon) {
            None
        } else if self.at_keyword(Keyword::Let)
            || self.at_keyword(Keyword::Const)
            || self.at_keyword(Keyword::Using)
        {
            Some(ForTarget::Variable(self.parse_variable_declaration(false)))
        } else if self.at_keyword(Keyword::Await)
            && self.peek_kind(1) == TokenKind::Keyword(Keyword::Using)
        {
            Some(ForTarget::Variable(self.parse_variable_declaration(true)))
        } else {
            Some(ForTarget::Expr(self.parse_expression()))
        };

        if let Some(target) = first {
            if self.at_keyword(Keyword::In) {
                self.reject_invalid_loop_target(&target, "in");
                self.bump();
                self.reject_loop_initializer(
                    &target,
                    "`for...in` declarations cannot have an initializer",
                );
                if is_await {
                    self.error(
                        Span::new(self.source, start, self.prev_end()),
                        "`for await` is only valid with `of`",
                    );
                }
                if matches!(
                    &target,
                    ForTarget::Variable(declaration)
                        if declaration.kind == VariableKind::Using
                ) {
                    self.error(
                        Span::new(self.source, start, self.prev_end()),
                        "`using` declarations are only allowed in `for...of`",
                    );
                }
                let iterable = Box::new(self.parse_expression());
                self.expect(TokenKind::RightParen, "`)` after `for...in` header");
                let body = Box::new(self.parse_statement());
                let end = self.prev_end();
                let span = Span::new(self.source, start, end);
                let id = self.alloc_id();
                return Statement {
                    id,
                    annotations,
                    kind: StmtKind::ForIn(ForInStmt {
                        label,
                        target: Box::new(target),
                        iterable,
                        body,
                        span,
                    }),
                    span,
                };
            }
            if self.at_keyword(Keyword::Of) {
                self.reject_invalid_loop_target(&target, "of");
                self.bump();
                self.reject_loop_initializer(
                    &target,
                    "`for...of` declarations cannot have an initializer",
                );
                let iterable = Box::new(self.parse_expression());
                self.expect(TokenKind::RightParen, "`)` after `for...of` header");
                let body = Box::new(self.parse_statement());
                let end = self.prev_end();
                let span = Span::new(self.source, start, end);
                let id = self.alloc_id();
                return Statement {
                    id,
                    annotations,
                    kind: StmtKind::ForOf(ForOfStmt {
                        label,
                        is_await,
                        target: Box::new(target),
                        iterable,
                        body,
                        span,
                    }),
                    span,
                };
            }
            if is_await {
                self.error(
                    Span::new(self.source, start, self.prev_end()),
                    "`for await` is only valid with `of`",
                );
            }
            self.expect(TokenKind::Semicolon, "`;` after `for` initializer");
            let condition = if self.at(TokenKind::Semicolon) {
                None
            } else {
                Some(Box::new(self.parse_expression()))
            };
            self.expect(TokenKind::Semicolon, "`;` after `for` condition");
            let update = if self.at(TokenKind::RightParen) {
                None
            } else {
                Some(Box::new(self.parse_expression()))
            };
            self.expect(TokenKind::RightParen, "`)` after `for` header");
            let body = Box::new(self.parse_statement());
            let end = self.prev_end();
            let span = Span::new(self.source, start, end);
            let id = self.alloc_id();
            return Statement {
                id,
                annotations,
                kind: StmtKind::For(ForStmt {
                    label,
                    init: Some(Box::new(target)),
                    condition,
                    update,
                    body,
                    span,
                }),
                span,
            };
        }

        if is_await {
            self.error(
                Span::new(self.source, start, self.prev_end()),
                "`for await` is only valid with `of`",
            );
        }
        self.expect(TokenKind::Semicolon, "`;` after `for` initializer");
        let condition = if self.at(TokenKind::Semicolon) {
            None
        } else {
            Some(Box::new(self.parse_expression()))
        };
        self.expect(TokenKind::Semicolon, "`;` after `for` condition");
        let update = if self.at(TokenKind::RightParen) {
            None
        } else {
            Some(Box::new(self.parse_expression()))
        };
        self.expect(TokenKind::RightParen, "`)` after `for` header");
        let body = Box::new(self.parse_statement());
        let end = self.prev_end();
        let span = Span::new(self.source, start, end);
        let id = self.alloc_id();
        Statement {
            id,
            annotations,
            kind: StmtKind::For(ForStmt {
                label,
                init: None,
                condition,
                update,
                body,
                span,
            }),
            span,
        }
    }

    fn parse_return_statement(&mut self, start: u32) -> Statement {
        let keyword = self.bump();
        let value = if self.at_asi_operand_end() {
            None
        } else {
            Some(ReturnValue::Expr(self.parse_expression()))
        };
        let end = self.prev_end().max(keyword.span.end);
        self.expect_eos();
        let span = Span::new(self.source, start, end);
        let id = self.alloc_id();
        Statement {
            id,
            annotations: Vec::new(),
            kind: StmtKind::Return(ReturnStmt { value, span }),
            span,
        }
    }

    fn parse_throw_statement(&mut self, start: u32) -> Statement {
        let keyword = self.bump();
        let value = if self.at_asi_operand_end() {
            self.error(keyword.span, "expected an expression after `throw`");
            self.placeholder_expr(keyword.span)
        } else {
            self.parse_expression()
        };
        let end = self.prev_end().max(keyword.span.end);
        self.expect_eos();
        let span = Span::new(self.source, start, end);
        let id = self.alloc_id();
        Statement {
            id,
            annotations: Vec::new(),
            kind: StmtKind::Throw(ThrowStmt { value, span }),
            span,
        }
    }

    pub(super) fn parse_type_return_statement(&mut self) -> ReturnStmt {
        let keyword = self.bump();
        let start = keyword.span.start;
        let value = if self.at_asi_operand_end() {
            self.error(
                keyword.span,
                "expected a type after `return` in a type block",
            );
            None
        } else {
            Some(ReturnValue::Type(self.parse_type()))
        };
        let end = self.prev_end().max(keyword.span.end);
        self.expect_eos();
        ReturnStmt {
            value,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_break_statement(&mut self, start: u32) -> Statement {
        let keyword = self.bump();
        let label = if self.has_no_line_terminator() && self.at_identifier() {
            self.parse_identifier()
        } else {
            None
        };
        let end = self.prev_end().max(keyword.span.end);
        self.expect_eos();
        let span = Span::new(self.source, start, end);
        let id = self.alloc_id();
        Statement {
            id,
            annotations: Vec::new(),
            kind: StmtKind::Break(BreakStmt { label, span }),
            span,
        }
    }

    fn parse_continue_statement(&mut self, start: u32) -> Statement {
        let keyword = self.bump();
        let label = if self.has_no_line_terminator() && self.at_identifier() {
            self.parse_identifier()
        } else {
            None
        };
        let end = self.prev_end().max(keyword.span.end);
        self.expect_eos();
        let span = Span::new(self.source, start, end);
        let id = self.alloc_id();
        Statement {
            id,
            annotations: Vec::new(),
            kind: StmtKind::Continue(ContinueStmt { label, span }),
            span,
        }
    }

    fn parse_try_statement(&mut self, start: u32) -> Statement {
        let keyword = self.bump();
        let (body, catches, finally, span) = self.parse_try_tail(keyword.span.start, start);
        let id = self.alloc_id();
        Statement {
            id,
            annotations: Vec::new(),
            kind: StmtKind::Try(TryStmt {
                body,
                catches,
                finally,
                span,
            }),
            span,
        }
    }

    /// Parses the shared `try BlockStmt (CatchClause+ Finally? | Finally)`
    /// tail used by both `TryStatement` and `TryExpression`.
    pub(super) fn parse_try_tail(
        &mut self,
        keyword_start: u32,
        start: u32,
    ) -> (BlockStmt, Vec<CatchClause>, Option<BlockStmt>, Span) {
        let body = self.parse_block_statement();
        let mut catches = Vec::new();
        while self.at_keyword(Keyword::Catch) {
            catches.push(self.parse_catch_clause());
        }
        let finally = if self.eat_keyword(Keyword::Finally) {
            Some(self.parse_block_statement())
        } else {
            None
        };
        if catches.is_empty() && finally.is_none() {
            self.error(
                Span::new(self.source, keyword_start, self.prev_end()),
                "`try` requires at least one `catch` or `finally` clause",
            );
        }
        let end = self.prev_end();
        let span = Span::new(self.source, start, end);
        (body, catches, finally, span)
    }

    fn parse_catch_clause(&mut self) -> CatchClause {
        let catch_keyword = self.bump();
        let binding = if self.eat(TokenKind::LeftParen) {
            let binding = self.parse_catch_binding();
            self.expect(TokenKind::RightParen, "`)` after catch binding");
            Some(binding)
        } else {
            None
        };
        let guard = if self.eat_keyword(Keyword::If) {
            self.expect(TokenKind::LeftParen, "`(` after `if` in catch guard");
            let guard = self.parse_expression();
            self.expect(TokenKind::RightParen, "`)` after catch guard");
            Some(guard)
        } else {
            None
        };
        let catch_body = self.parse_block_statement();
        let end = catch_body.span.end;
        CatchClause {
            binding,
            guard,
            body: catch_body,
            span: Span::new(self.source, catch_keyword.span.start, end),
        }
    }

    /// Parses either the dual-parameter effect pattern
    /// `TypeRef.op(args...), resume` or an ordinary catch pattern.
    fn parse_catch_binding(&mut self) -> CatchBinding {
        if self.at_effect_catch_start() {
            if let Some(pattern) = self.parse_effect_catch_pattern() {
                return CatchBinding::Effect(pattern);
            }
        }
        CatchBinding::Pattern(self.parse_pattern())
    }

    /// Speculatively parses `TypeReference "." Identifier "(" patterns ")" "," Identifier`.
    ///
    /// Returns `None` (and reports no diagnostics) when the tokens do not form
    /// a complete dual-parameter effect catch pattern. A qualified type name
    /// without type arguments (`State.get(...)`) is consumed as one qualified
    /// name by [`Self::parse_type_reference`]; the final segment is split off
    /// as the operation name when it is directly followed by `(`.
    fn parse_effect_catch_pattern(&mut self) -> Option<EffectCatchPattern> {
        let baseline = self.diagnostics.len();
        if !super::is_identifier_kind(self.current_kind()) {
            return None;
        }
        let start = self.current().span.start;
        let reference = self.parse_type_reference();
        let (effect_type, operation) = if self.at(TokenKind::Dot) {
            let _dot = self.bump();
            let operation = self.expect_member_name("after `.` in effect catch pattern");
            (reference, operation)
        } else if reference.type_args.is_empty()
            && reference.name.parts.len() >= 2
            && self.at(TokenKind::LeftParen)
        {
            let mut parts = reference.name.parts;
            let operation = parts.pop()?;
            let name_start = parts.first()?.span.start;
            let name_end = parts.last()?.span.end;
            let name = QualifiedName {
                parts,
                span: Span::new(self.source, name_start, name_end),
            };
            (
                TypeReference {
                    name,
                    type_args: Vec::new(),
                    effect_args: Vec::new(),
                    span: Span::new(self.source, name_start, name_end),
                },
                operation,
            )
        } else {
            return None;
        };
        self.expect(TokenKind::LeftParen, "`(` after effect operation name");
        let mut args = Vec::new();
        if !self.at(TokenKind::RightParen) {
            args.push(self.parse_pattern());
            while self.eat(TokenKind::Comma) {
                if self.at(TokenKind::RightParen) {
                    self.error(
                        self.current().span,
                        "expected an effect operation argument pattern after `,`",
                    );
                    break;
                }
                args.push(self.parse_pattern());
            }
        }
        self.expect(
            TokenKind::RightParen,
            "`)` after effect operation arguments",
        );
        self.expect(TokenKind::Comma, "`,` before the resume identifier");
        let resume = self.expect_identifier("for the resume parameter");
        if self.diagnostics.len() != baseline {
            return None;
        }
        let end = resume.span.end;
        Some(EffectCatchPattern {
            span: Span::new(self.source, start, end),
            effect_type,
            operation,
            args,
            resume,
        })
    }

    /// Whether the current position starts a complete dual-parameter effect
    /// catch pattern. Speculative parsing keeps enum/qualified patterns such as
    /// `catch (MyEnum.Variant(x))` on the ordinary pattern path.
    fn at_effect_catch_start(&mut self) -> bool {
        if !super::is_identifier_kind(self.current_kind()) {
            return false;
        }
        let checkpoint = self.checkpoint();
        let matched = self.parse_effect_catch_pattern().is_some();
        self.restore(checkpoint);
        matched
    }

    fn at_deleted_var_declaration(&self) -> bool {
        self.at_identifier()
            && self.current_ident_text() == Some("var")
            && matches!(self.peek_kind(1), TokenKind::LeftBracket | TokenKind::Ident)
            || self.at_identifier()
                && self.current_ident_text() == Some("var")
                && super::is_identifier_kind(self.peek_kind(1))
    }

    fn at_deleted_delete_operator(&self) -> bool {
        if !(self.at_identifier() && self.current_ident_text() == Some("delete")) {
            return false;
        }
        match self.peek_kind(1) {
            TokenKind::IntLiteral
            | TokenKind::FloatLiteral
            | TokenKind::StringLiteral
            | TokenKind::TemplateNoSub
            | TokenKind::TemplateHead => true,
            TokenKind::Keyword(keyword) => matches!(
                keyword,
                Keyword::True
                    | Keyword::False
                    | Keyword::Null
                    | Keyword::Undefined
                    | Keyword::This
                    | Keyword::Super
                    | Keyword::New
                    | Keyword::Await
                    | Keyword::Function
                    | Keyword::Class
                    | Keyword::Void
                    | Keyword::Typeof
                    | Keyword::Import
            ),
            kind => super::is_identifier_kind(kind),
        }
    }
}
