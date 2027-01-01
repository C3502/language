//! AST traversal that filters module items, statements, and expressions.

use tsp_syntax::ast::{
    BlockStmt, ExportDefaultDeclaration, Expr, ExprKind, IfStmt, MatchArmBody, ModuleItem,
    NamespaceItem, ReturnValue, Statement, StmtKind, TemplatePart, TryStmt, YieldValue,
};

use super::annotations::{
    module_item_all_phases, module_item_annotations, module_item_span, namespace_item_all_phases,
    namespace_item_annotations, namespace_item_span, statement_all_phases, statement_annotations,
};
use super::specificity::{
    function_info_from_module_item, function_info_from_statement, specificity_decisions,
};
use super::{FilterContext, GroupInfo, KeepDecision};

impl FilterContext {
    pub(super) fn filter_module_items(&mut self, items: &[ModuleItem]) -> Vec<ModuleItem> {
        let mut survivors: Vec<&ModuleItem> = Vec::new();
        let mut infos: Vec<Option<GroupInfo>> = Vec::new();
        for item in items {
            let (condition, conditional) = self.evaluate_annotations(
                module_item_annotations(item),
                module_item_all_phases(item, self.declaration_file),
            );
            if !condition.matches(self.target) {
                self.record_inactive(
                    module_item_span(item),
                    module_item_annotations(item),
                    condition.sample_target(self.target),
                );
                continue;
            }
            infos.push(function_info_from_module_item(item, condition, conditional));
            survivors.push(item);
        }
        let decisions = specificity_decisions(&infos, &mut self.diagnostics);
        let mut result = Vec::new();
        for ((item, info), decision) in survivors.into_iter().zip(infos).zip(decisions) {
            match decision {
                KeepDecision::Keep => result.push(self.filter_module_item_children(item)),
                KeepDecision::Inactive(winner) => self.record_shadowed(
                    module_item_span(item),
                    module_item_annotations(item),
                    info.map(|info| info.condition),
                    winner,
                ),
            }
        }
        result
    }

    pub(super) fn filter_module_item_children(&mut self, item: &ModuleItem) -> ModuleItem {
        match item {
            ModuleItem::Import(_) => item.clone(),
            ModuleItem::Export(_) => item.clone(),
            ModuleItem::ExportDefault(declaration) => {
                ModuleItem::ExportDefault(ExportDefaultDeclaration {
                    expr: self.filter_expr(&declaration.expr),
                    ..declaration.clone()
                })
            }
            ModuleItem::Statement(statement) => {
                ModuleItem::Statement(self.filter_statement_children(statement))
            }
        }
    }

    pub(super) fn filter_namespace_items(&mut self, items: &[NamespaceItem]) -> Vec<NamespaceItem> {
        let mut survivors: Vec<&NamespaceItem> = Vec::new();
        let mut infos: Vec<Option<GroupInfo>> = Vec::new();
        for item in items {
            let (condition, conditional) = self.evaluate_annotations(
                namespace_item_annotations(item),
                namespace_item_all_phases(item, self.declaration_file),
            );
            if !condition.matches(self.target) {
                self.record_inactive(
                    namespace_item_span(item),
                    namespace_item_annotations(item),
                    condition.sample_target(self.target),
                );
                continue;
            }
            let info = match item {
                NamespaceItem::Statement(statement) => {
                    function_info_from_statement(statement, condition, conditional)
                }
                _ => None,
            };
            infos.push(info);
            survivors.push(item);
        }
        let decisions = specificity_decisions(&infos, &mut self.diagnostics);
        let mut result = Vec::new();
        for ((item, info), decision) in survivors.into_iter().zip(infos).zip(decisions) {
            match decision {
                KeepDecision::Keep => match item {
                    NamespaceItem::Import(_) | NamespaceItem::Export(_) => {
                        result.push(item.clone())
                    }
                    NamespaceItem::Statement(statement) => {
                        result.push(NamespaceItem::Statement(
                            self.filter_statement_children(statement),
                        ));
                    }
                },
                KeepDecision::Inactive(winner) => self.record_shadowed(
                    namespace_item_span(item),
                    namespace_item_annotations(item),
                    info.map(|info| info.condition),
                    winner,
                ),
            }
        }
        result
    }

    pub(super) fn filter_statement_list(&mut self, statements: &[Statement]) -> Vec<Statement> {
        let mut survivors: Vec<&Statement> = Vec::new();
        let mut infos: Vec<Option<GroupInfo>> = Vec::new();
        for statement in statements {
            let annotations = statement_annotations(statement);
            let (condition, conditional) = self.evaluate_annotations(
                annotations,
                statement_all_phases(statement, self.declaration_file),
            );
            if !condition.matches(self.target) {
                self.record_inactive(
                    statement.span,
                    annotations,
                    condition.sample_target(self.target),
                );
                continue;
            }
            infos.push(function_info_from_statement(
                statement,
                condition,
                conditional,
            ));
            survivors.push(statement);
        }
        let decisions = specificity_decisions(&infos, &mut self.diagnostics);
        let mut result = Vec::new();
        for ((statement, info), decision) in survivors.into_iter().zip(infos).zip(decisions) {
            match decision {
                KeepDecision::Keep => result.push(self.filter_statement_children(statement)),
                KeepDecision::Inactive(winner) => self.record_shadowed(
                    statement.span,
                    statement_annotations(statement),
                    info.map(|info| info.condition),
                    winner,
                ),
            }
        }
        result
    }

    pub(super) fn filter_statement(&mut self, statement: &Statement) -> Option<Statement> {
        let annotations = statement_annotations(statement);
        let (condition, _) = self.evaluate_annotations(
            annotations,
            statement_all_phases(statement, self.declaration_file),
        );
        if !condition.matches(self.target) {
            self.record_inactive(
                statement.span,
                annotations,
                condition.sample_target(self.target),
            );
            return None;
        }
        Some(self.filter_statement_children(statement))
    }

    pub(super) fn filter_statement_or_empty(&mut self, statement: &Statement) -> Statement {
        self.filter_statement(statement)
            .unwrap_or_else(|| empty_statement_from(statement))
    }

    pub(super) fn filter_statement_children(&mut self, statement: &Statement) -> Statement {
        let kind = match &statement.kind {
            StmtKind::Block(block) => StmtKind::Block(self.filter_block(block)),
            StmtKind::Variable(variable) => {
                let mut variable = variable.clone();
                if let Some(default) = &mut variable.default {
                    **default = self.filter_expr(default);
                }
                StmtKind::Variable(variable)
            }
            StmtKind::TypeAlias(alias) => StmtKind::TypeAlias(alias.clone()),
            StmtKind::If(branch) => StmtKind::If(self.filter_if(branch)),
            StmtKind::While(loop_stmt) => {
                let mut loop_stmt = loop_stmt.clone();
                loop_stmt.condition = self.filter_expr(&loop_stmt.condition);
                *loop_stmt.body = self.filter_statement_or_empty(&loop_stmt.body);
                StmtKind::While(loop_stmt)
            }
            StmtKind::DoWhile(loop_stmt) => {
                let mut loop_stmt = loop_stmt.clone();
                *loop_stmt.body = self.filter_statement_or_empty(&loop_stmt.body);
                loop_stmt.condition = self.filter_expr(&loop_stmt.condition);
                StmtKind::DoWhile(loop_stmt)
            }
            StmtKind::For(loop_stmt) => {
                let mut loop_stmt = loop_stmt.clone();
                if let Some(init) = &mut loop_stmt.init {
                    **init = self.filter_for_target(init);
                }
                if let Some(condition) = &mut loop_stmt.condition {
                    **condition = self.filter_expr(condition);
                }
                if let Some(update) = &mut loop_stmt.update {
                    **update = self.filter_expr(update);
                }
                *loop_stmt.body = self.filter_statement_or_empty(&loop_stmt.body);
                StmtKind::For(loop_stmt)
            }
            StmtKind::ForIn(loop_stmt) => {
                let mut loop_stmt = loop_stmt.clone();
                *loop_stmt.target = self.filter_for_target(&loop_stmt.target);
                loop_stmt.iterable = Box::new(self.filter_expr(&loop_stmt.iterable));
                *loop_stmt.body = self.filter_statement_or_empty(&loop_stmt.body);
                StmtKind::ForIn(loop_stmt)
            }
            StmtKind::ForOf(loop_stmt) => {
                let mut loop_stmt = loop_stmt.clone();
                *loop_stmt.target = self.filter_for_target(&loop_stmt.target);
                loop_stmt.iterable = Box::new(self.filter_expr(&loop_stmt.iterable));
                *loop_stmt.body = self.filter_statement_or_empty(&loop_stmt.body);
                StmtKind::ForOf(loop_stmt)
            }
            StmtKind::Return(return_stmt) => {
                let mut return_stmt = return_stmt.clone();
                if let Some(ReturnValue::Expr(expr)) = &mut return_stmt.value {
                    *expr = self.filter_expr(expr);
                }
                StmtKind::Return(return_stmt)
            }
            StmtKind::Break(break_stmt) => StmtKind::Break(break_stmt.clone()),
            StmtKind::Continue(continue_stmt) => StmtKind::Continue(continue_stmt.clone()),
            StmtKind::Throw(throw_stmt) => {
                let mut throw_stmt = throw_stmt.clone();
                throw_stmt.value = self.filter_expr(&throw_stmt.value);
                StmtKind::Throw(throw_stmt)
            }
            StmtKind::Try(try_stmt) => StmtKind::Try(self.filter_try(try_stmt)),
            StmtKind::Expr {
                expr,
                has_semicolon,
            } => StmtKind::Expr {
                expr: self.filter_expr(expr),
                has_semicolon: *has_semicolon,
            },
            StmtKind::Decl(declaration) => {
                StmtKind::Decl(Box::new(self.filter_declaration_children(declaration)))
            }
        };
        Statement {
            id: statement.id,
            annotations: statement.annotations.clone(),
            kind,
            span: statement.span,
        }
    }

    pub(super) fn filter_if(&mut self, branch: &IfStmt) -> IfStmt {
        IfStmt {
            condition: self.filter_expr(&branch.condition),
            then_branch: Box::new(self.filter_statement_or_empty(&branch.then_branch)),
            else_branch: branch
                .else_branch
                .as_ref()
                .map(|else_branch| Box::new(self.filter_statement_or_empty(else_branch))),
            span: branch.span,
        }
    }

    pub(super) fn filter_for_target(
        &mut self,
        target: &tsp_syntax::ast::ForTarget,
    ) -> tsp_syntax::ast::ForTarget {
        match target {
            tsp_syntax::ast::ForTarget::Variable(variable) => {
                let mut variable = variable.clone();
                if let Some(default) = &mut variable.default {
                    **default = self.filter_expr(default);
                }
                tsp_syntax::ast::ForTarget::Variable(variable)
            }
            tsp_syntax::ast::ForTarget::Expr(expr) => {
                tsp_syntax::ast::ForTarget::Expr(self.filter_expr(expr))
            }
        }
    }

    pub(super) fn filter_try(&mut self, try_stmt: &TryStmt) -> TryStmt {
        TryStmt {
            body: self.filter_block(&try_stmt.body),
            catches: try_stmt
                .catches
                .iter()
                .map(|catch| {
                    let binding = match &catch.binding {
                        Some(tsp_syntax::ast::CatchBinding::Effect(effect)) => {
                            Some(tsp_syntax::ast::CatchBinding::Effect(effect.clone()))
                        }
                        Some(tsp_syntax::ast::CatchBinding::Pattern(pattern)) => {
                            Some(tsp_syntax::ast::CatchBinding::Pattern(pattern.clone()))
                        }
                        None => None,
                    };
                    tsp_syntax::ast::CatchClause {
                        binding,
                        guard: catch.guard.as_ref().map(|guard| self.filter_expr(guard)),
                        body: self.filter_block(&catch.body),
                        span: catch.span,
                    }
                })
                .collect(),
            finally: try_stmt
                .finally
                .as_ref()
                .map(|block| self.filter_block(block)),
            span: try_stmt.span,
        }
    }

    pub(super) fn filter_block(&mut self, block: &BlockStmt) -> BlockStmt {
        BlockStmt {
            statements: self.filter_statement_list(&block.statements),
            span: block.span,
        }
    }

    pub(super) fn filter_expr(&mut self, expr: &Expr) -> Expr {
        let mut expr = expr.clone();
        self.filter_expr_in_place(&mut expr);
        expr
    }

    pub(super) fn filter_expr_in_place(&mut self, expr: &mut Expr) {
        match &mut expr.kind {
            ExprKind::Literal(_)
            | ExprKind::Ident(_)
            | ExprKind::This
            | ExprKind::Super
            | ExprKind::Import(_) => {}
            ExprKind::Paren(inner) => self.filter_expr_in_place(inner),
            ExprKind::Array(elements) => {
                for element in elements.iter_mut().flatten() {
                    self.filter_expr_in_place(&mut element.expr);
                }
            }
            ExprKind::Template(template) => {
                if let Some(tag) = &mut template.tag {
                    self.filter_expr_in_place(tag);
                }
                for part in &mut template.parts {
                    if let TemplatePart::Interpolation(interpolation) = part {
                        self.filter_expr_in_place(&mut interpolation.expr);
                    }
                }
            }
            ExprKind::Unary { operand, .. } | ExprKind::Update { operand, .. } => {
                self.filter_expr_in_place(operand);
            }
            ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
                self.filter_expr_in_place(left);
                self.filter_expr_in_place(right);
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                self.filter_expr_in_place(condition);
                self.filter_expr_in_place(then_branch);
                self.filter_expr_in_place(else_branch);
            }
            ExprKind::InstanceOf { expr, .. } | ExprKind::As { expr, .. } => {
                self.filter_expr_in_place(expr);
            }
            ExprKind::Await(inner) => self.filter_expr_in_place(inner),
            ExprKind::Yield { value, .. } => {
                if let Some(YieldValue::Expr(value)) = value {
                    self.filter_expr_in_place(value);
                }
            }
            ExprKind::Member { object, .. } => self.filter_expr_in_place(object),
            ExprKind::Index { object, index, .. } => {
                self.filter_expr_in_place(object);
                self.filter_expr_in_place(index);
            }
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => {
                self.filter_expr_in_place(callee);
                for argument in args {
                    self.filter_expr_in_place(&mut argument.expr);
                }
                if let Some(closure) = trailing_closure {
                    *closure = self.filter_block(closure);
                }
            }
            ExprKind::ArrowFunction(arrow) => {
                self.filter_arrow_body(&mut arrow.body);
            }
            ExprKind::GeneratorFunction(generator) => {
                generator.body = self.filter_block(&generator.body);
            }
            ExprKind::Match(match_expr) => {
                self.filter_expr_in_place(&mut match_expr.scrutinee);
                for arm in &mut match_expr.arms {
                    if let Some(guard) = &mut arm.guard {
                        self.filter_expr_in_place(guard);
                    }
                    match &mut arm.body {
                        MatchArmBody::Block(block) => *block = self.filter_block(block),
                        MatchArmBody::Expr(expr) => self.filter_expr_in_place(expr),
                    }
                }
            }
            ExprKind::Try(try_expr) => {
                try_expr.body = self.filter_block(&try_expr.body);
                for catch in &mut try_expr.catches {
                    if let Some(guard) = &mut catch.guard {
                        self.filter_expr_in_place(guard);
                    }
                    catch.body = self.filter_block(&catch.body);
                }
                if let Some(finally) = &mut try_expr.finally {
                    *finally = self.filter_block(finally);
                }
            }
            ExprKind::Quote(quote) => {
                for part in &mut quote.parts {
                    if let tsp_syntax::ast::QuotePart::Interpolation(interpolation) = part {
                        self.filter_expr_in_place(&mut interpolation.expr);
                    }
                }
            }
        }
    }

    pub(super) fn filter_arrow_body(&mut self, body: &mut tsp_syntax::ast::ArrowBody) {
        match body {
            tsp_syntax::ast::ArrowBody::Block(block) => *block = self.filter_block(block),
            tsp_syntax::ast::ArrowBody::Expr(expr) => self.filter_expr_in_place(expr),
        }
    }
}

fn empty_statement_from(statement: &Statement) -> Statement {
    Statement {
        id: statement.id,
        annotations: Vec::new(),
        kind: StmtKind::Block(BlockStmt {
            statements: Vec::new(),
            span: statement.span,
        }),
        span: statement.span,
    }
}
