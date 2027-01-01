//! Statement and expression traversal for promise rejection flow.
//!
//! Statements feed rejection types into a per-function accumulator, with
//! `try`/`catch` clauses applying covered error types to the remaining set.
//! Expressions contribute rejections whenever an `await` operand resolves to a
//! `Promise<T, E>`; ordinary nested expressions just propagate the accumulator.

use tsp_syntax::ast::{
    AssignOp, BlockStmt, CatchClause, Expr, ExprKind, MatchArmBody, Pattern, PatternKind,
    Statement, StmtKind, TryStmt,
};

use crate::ty::TypeId;

use super::super::{promise_rejections, FlowContext};
use super::FunctionFlow;

impl FunctionFlow<'_, '_> {
    pub(super) fn statement(&mut self, statement: &Statement, rejects: &mut Vec<TypeId>) {
        match &statement.kind {
            StmtKind::Block(block) => self.block_into(block, rejects),
            StmtKind::Variable(variable) => {
                if let Some(default) = &variable.default {
                    self.expr(default, rejects);
                }
            }
            StmtKind::TypeAlias(_) | StmtKind::Break(_) | StmtKind::Continue(_) => {}
            StmtKind::If(if_stmt) => {
                self.expr(&if_stmt.condition, rejects);
                self.statement(&if_stmt.then_branch, rejects);
                if let Some(else_branch) = &if_stmt.else_branch {
                    self.statement(else_branch, rejects);
                }
            }
            StmtKind::While(while_stmt) => {
                self.expr(&while_stmt.condition, rejects);
                self.statement(&while_stmt.body, rejects);
            }
            StmtKind::DoWhile(do_while) => {
                self.statement(&do_while.body, rejects);
                self.expr(&do_while.condition, rejects);
            }
            StmtKind::For(for_stmt) => {
                if let Some(init) = &for_stmt.init {
                    self.for_target(init, rejects);
                }
                if let Some(condition) = &for_stmt.condition {
                    self.expr(condition, rejects);
                }
                if let Some(update) = &for_stmt.update {
                    self.expr(update, rejects);
                }
                self.statement(&for_stmt.body, rejects);
            }
            StmtKind::ForIn(for_in) => {
                self.for_target(&for_in.target, rejects);
                self.expr(&for_in.iterable, rejects);
                self.statement(&for_in.body, rejects);
            }
            StmtKind::ForOf(for_of) => {
                self.for_target(&for_of.target, rejects);
                self.expr(&for_of.iterable, rejects);
                self.statement(&for_of.body, rejects);
            }
            StmtKind::Return(return_stmt) => {
                if let Some(tsp_syntax::ast::ReturnValue::Expr(inner)) = &return_stmt.value {
                    self.expr(inner, rejects);
                }
            }
            StmtKind::Throw(throw_stmt) => self.throw_statement(throw_stmt, rejects),
            StmtKind::Try(try_stmt) => self.try_statement(try_stmt, rejects),
            StmtKind::Expr { expr, .. } => self.expr(expr, rejects),
            StmtKind::Decl(declaration) => {
                // The sync-only module pass only inspects top-level executable
                // statements; declarations own their bodies and were already
                // analyzed by the primary pass.
                if !self.sync_only {
                    self.declaration(declaration);
                }
            }
        }
    }

    fn throw_statement(
        &mut self,
        throw_stmt: &tsp_syntax::ast::ThrowStmt,
        rejects: &mut Vec<TypeId>,
    ) {
        self.expr(&throw_stmt.value, rejects);
        let Some(ty) = self.context.expr_type(&throw_stmt.value) else {
            return;
        };
        if let Some(error) = self.context.error_type() {
            if !matches!(ty, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
                && !self.context.is_assignable(ty, error)
            {
                let found = self.context.display(ty);
                let wanted = self.context.display(error);
                self.context.error(
                    &mut *self.diagnostics,
                    "E4030",
                    format!("`throw` value must be an `Error` subtype, found `{found}`"),
                    throw_stmt.span,
                    format!("expected `{wanted}`"),
                );
            }
        }
        if !matches!(ty, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER) {
            self.saw_rejection_source = true;
            rejects.push(ty);
        }
    }

    fn for_target(&mut self, target: &tsp_syntax::ast::ForTarget, rejects: &mut Vec<TypeId>) {
        match target {
            tsp_syntax::ast::ForTarget::Variable(variable) => {
                if let Some(default) = &variable.default {
                    self.expr(default, rejects);
                }
            }
            tsp_syntax::ast::ForTarget::Expr(expr) => self.expr(expr, rejects),
        }
    }

    fn try_statement(&mut self, try_stmt: &TryStmt, rejects: &mut Vec<TypeId>) {
        if !self.is_async
            && try_stmt.catches.iter().any(|catch| {
                matches!(
                    catch.binding,
                    Some(tsp_syntax::ast::CatchBinding::Pattern(_))
                )
            })
        {
            self.catch_spans.push(try_stmt.span);
        }
        self.try_parts(
            &try_stmt.body,
            &try_stmt.catches,
            try_stmt.finally.as_ref(),
            rejects,
        );
    }

    fn try_parts(
        &mut self,
        body: &BlockStmt,
        catches: &[CatchClause],
        finally: Option<&BlockStmt>,
        rejects: &mut Vec<TypeId>,
    ) {
        let mut remaining = Vec::new();
        self.block_into(body, &mut remaining);
        let mut catch_rejects = Vec::new();
        for catch in catches {
            let is_effect = matches!(
                catch.binding,
                Some(tsp_syntax::ast::CatchBinding::Effect(_))
            );
            // `resume(value)` re-enters the protected body. Errors it can
            // throw therefore remain subject to sibling catch clauses, while
            // errors raised directly by the handler body run outside this
            // `try` and must continue to escape it.
            let resume_throws = remaining.clone();
            if catch.guard.is_none() {
                let context = self.context;
                apply_catch_pattern(context, catch.pattern(), &mut remaining);
            }
            let mut clause_rejects = Vec::new();
            if let Some(guard) = &catch.guard {
                self.expr(guard, &mut clause_rejects);
            }
            self.block_into(&catch.body, &mut clause_rejects);
            if is_effect {
                let context = self.context;
                clause_rejects.retain(|reject| {
                    !resume_throws
                        .iter()
                        .any(|uncaught| context.is_assignable(*reject, *uncaught))
                });
            }
            catch_rejects.extend(clause_rejects);
        }
        if let Some(finally) = finally {
            self.block_into(finally, rejects);
        }
        rejects.extend(remaining);
        rejects.extend(catch_rejects);
    }

    fn try_expression(&mut self, try_expr: &tsp_syntax::ast::TryExpr, rejects: &mut Vec<TypeId>) {
        if !self.is_async
            && try_expr.catches.iter().any(|catch| {
                matches!(
                    catch.binding,
                    Some(tsp_syntax::ast::CatchBinding::Pattern(_))
                )
            })
        {
            self.catch_spans.push(try_expr.span);
        }
        self.try_parts(
            &try_expr.body,
            &try_expr.catches,
            try_expr.finally.as_ref(),
            rejects,
        );
    }

    pub(super) fn expr(&mut self, expr: &Expr, rejects: &mut Vec<TypeId>) {
        match &expr.kind {
            ExprKind::Literal(_) | ExprKind::Ident(_) | ExprKind::This | ExprKind::Super => {}
            ExprKind::Paren(inner) => self.expr(inner, rejects),
            ExprKind::Array(elements) => {
                for element in elements.iter().flatten() {
                    self.expr(&element.expr, rejects);
                }
            }
            ExprKind::Template(template) => {
                if let Some(tag) = &template.tag {
                    self.expr(tag, rejects);
                }
                for part in &template.parts {
                    if let tsp_syntax::ast::TemplatePart::Interpolation(interpolation) = part {
                        self.expr(&interpolation.expr, rejects);
                    }
                }
            }
            ExprKind::Unary { operand, .. } => self.expr(operand, rejects),
            ExprKind::Update { operand, .. } => {
                // Updates both read and write the target property.
                self.assign_target(operand, AssignOp::AddAssign, rejects);
            }
            ExprKind::Binary { left, right, .. } => {
                self.expr(left, rejects);
                self.expr(right, rejects);
            }
            ExprKind::Assign { op, left, right } => {
                self.assign_target(left, *op, rejects);
                self.expr(right, rejects);
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                self.expr(condition, rejects);
                self.expr(then_branch, rejects);
                self.expr(else_branch, rejects);
            }
            ExprKind::InstanceOf { expr: inner, .. } | ExprKind::As { expr: inner, .. } => {
                self.expr(inner, rejects)
            }
            ExprKind::Await(inner) => {
                self.expr(inner, rejects);
                if self.sync_only {
                    return;
                }
                if let Some(operand_ty) = self.context.expr_type(inner) {
                    let members = promise_rejections(self.context.arena(), operand_ty);
                    if !members.is_empty() {
                        self.saw_rejection_source = true;
                        rejects.extend(members);
                    }
                }
            }
            ExprKind::Yield { value, .. } => {
                if let Some(tsp_syntax::ast::YieldValue::Expr(inner)) = value {
                    self.expr(inner, rejects);
                }
            }
            ExprKind::Member {
                object, property, ..
            } => {
                self.expr(object, rejects);
                if let Some(ty) = self.context.expr_type(object) {
                    let (read, _) = self.context.accessor_throws(ty, &property.name);
                    self.record_throw(read, rejects);
                }
            }
            ExprKind::Index { object, index, .. } => {
                self.expr(object, rejects);
                self.expr(index, rejects);
            }
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => {
                self.expr(callee, rejects);
                for argument in args {
                    self.expr(&argument.expr, rejects);
                }
                if let Some(closure) = trailing_closure {
                    if !self.sync_only {
                        self.block_into(closure, rejects);
                    }
                }
                let throws = self.context.call_throws(expr);
                self.record_throw(throws, rejects);
            }
            ExprKind::ArrowFunction(arrow) => {
                if !self.sync_only {
                    self.arrow_function(expr.id, arrow);
                }
            }
            ExprKind::GeneratorFunction(generator) => {
                if !self.sync_only {
                    self.generator_function(expr.id, generator);
                }
            }
            ExprKind::Match(match_expr) => {
                self.expr(&match_expr.scrutinee, rejects);
                for arm in &match_expr.arms {
                    if let Some(guard) = &arm.guard {
                        self.expr(guard, rejects);
                    }
                    match &arm.body {
                        MatchArmBody::Block(block) => self.block_into(block, rejects),
                        MatchArmBody::Expr(body) => self.expr(body, rejects),
                    }
                }
            }
            ExprKind::Import(_) => {}
            ExprKind::Quote(quote) => {
                for part in &quote.parts {
                    if let tsp_syntax::ast::QuotePart::Interpolation(interpolation) = part {
                        self.expr(&interpolation.expr, rejects);
                    }
                }
            }
            ExprKind::Try(try_expr) => self.try_expression(try_expr, rejects),
        }
    }

    fn record_throw(&mut self, ty: TypeId, rejects: &mut Vec<TypeId>) {
        if !matches!(ty, TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN) {
            self.saw_rejection_source = true;
            rejects.push(ty);
        }
    }

    /// Walks an assignment target without treating a plain `obj.prop = value`
    /// property write as a getter read. Compound assignments and updates both
    /// read and write the property.
    fn assign_target(&mut self, target: &Expr, op: AssignOp, rejects: &mut Vec<TypeId>) {
        match &target.kind {
            ExprKind::Member {
                object, property, ..
            } => {
                self.expr(object, rejects);
                if let Some(ty) = self.context.expr_type(object) {
                    let (read, write) = self.context.accessor_throws(ty, &property.name);
                    if op != AssignOp::Assign {
                        self.record_throw(read, rejects);
                    }
                    self.record_throw(write, rejects);
                }
            }
            ExprKind::Paren(inner) | ExprKind::As { expr: inner, .. } => {
                self.assign_target(inner, op, rejects);
            }
            _ => self.expr(target, rejects),
        }
    }
}

/// Applies one unguarded catch pattern to the remaining rejection set.
fn apply_catch_pattern(
    context: &FlowContext<'_>,
    pattern: Option<&Pattern>,
    remaining: &mut Vec<TypeId>,
) {
    let Some(pattern) = pattern else {
        remaining.clear();
        return;
    };
    let mut catches_all = false;
    let mut covered = Vec::new();
    collect_catch_coverage(context, pattern, &mut catches_all, &mut covered, 0);
    if catches_all {
        remaining.clear();
        return;
    }
    for error_type in covered {
        if matches!(error_type, TypeId::ERROR | TypeId::UNKNOWN) {
            continue;
        }
        remaining.retain(|member| !context.is_assignable(*member, error_type));
    }
}

fn collect_catch_coverage(
    context: &FlowContext<'_>,
    pattern: &Pattern,
    catches_all: &mut bool,
    covered: &mut Vec<TypeId>,
    depth: u32,
) {
    if depth > 32 || *catches_all {
        return;
    }
    match &pattern.kind {
        PatternKind::Ident { .. } | PatternKind::Wildcard => {
            *catches_all = true;
        }
        // Array patterns do not cover every rejection shape. In particular a
        // destructuring pattern must never suppress unhandled rejections.
        PatternKind::Array { .. } => {}
        PatternKind::Type { name, .. } => {
            if let Some(ty) = context
                .symbol_at_span(name.span)
                .and_then(|symbol| context.binding_type(symbol))
            {
                covered.push(ty);
            }
        }
        PatternKind::Or(alternatives) => {
            for alternative in alternatives {
                collect_catch_coverage(context, alternative, catches_all, covered, depth + 1);
            }
        }
        PatternKind::Literal(_) | PatternKind::FloatConstant(_) | PatternKind::Enum { .. } => {}
    }
}
