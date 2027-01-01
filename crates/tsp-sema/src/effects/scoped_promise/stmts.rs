//! Statement, declaration, and block-scope walking for scoped promises.

use tsp_syntax::ast::{
    BlockStmt, ClassDeclaration, ClassMember, Declaration, Expr, ExprKind, ForTarget,
    FunctionDeclaration, NamespaceItem, ReturnValue, Statement, StmtKind, VariableKind,
};

use super::super::walk_symbols::binding_symbol;
use super::{ScopedPromisePass, UsingBinding};
use crate::check::CapabilityAnnotation;
use crate::module_graph::ModuleId;
use crate::symbol::SymbolId;

impl<'a, 'b> ScopedPromisePass<'a, 'b> {
    pub(super) fn walk_block(
        &mut self,
        block: &BlockStmt,
        module: ModuleId,
        env: &super::LexicalEnv,
        depth: usize,
        function_body: bool,
    ) -> Option<super::Taint> {
        let mut env = env.clone();
        self.enter_block(depth, function_body);
        let statement_count = block.statements.len();
        for (index, statement) in block.statements.iter().enumerate() {
            self.walk_statement(
                statement,
                module,
                &mut env,
                depth,
                function_body && index + 1 == statement_count,
            );
        }
        self.exit_block(function_body)
    }

    pub(super) fn walk_nested_statement(
        &mut self,
        statement: &Statement,
        module: ModuleId,
        env: &super::LexicalEnv,
        depth: usize,
    ) {
        let active_using = self.active_using;
        let mut nested = env.clone();
        self.walk_statement(statement, module, &mut nested, depth, false);
        self.active_using = active_using;
    }

    pub(super) fn walk_statement(
        &mut self,
        statement: &Statement,
        module: ModuleId,
        env: &mut super::LexicalEnv,
        depth: usize,
        is_tail: bool,
    ) {
        if self.active_using == 0 && !self.span_contains_using(statement.span, module) {
            return;
        }
        match &statement.kind {
            StmtKind::Block(block) => {
                let _ = self.walk_block(block, module, env, depth + 1, false);
            }
            StmtKind::Variable(variable) => {
                let taint = variable
                    .default
                    .as_ref()
                    .and_then(|default| self.walk_initializer(default, module, env));
                let closure_taint = variable
                    .default
                    .as_ref()
                    .and_then(|default| self.closure_taint_of_expr(default, module));
                let Some(symbol) = binding_symbol(self.analyzer.analysis, &variable.pattern) else {
                    return;
                };
                let block = self.current_block();
                self.binding_block.insert(symbol, block);
                self.binding_span.insert(symbol, variable.span);
                if variable.kind == VariableKind::Using {
                    self.using_bindings.insert(
                        symbol,
                        UsingBinding {
                            declaration: variable.span,
                            depth: self.blocks[block.0].depth,
                            block,
                        },
                    );
                    self.active_using += 1;
                }
                self.install_provides(statement, symbol, env);
                if let Some(taint) = taint.and_then(|taint| self.live_taint(&taint)) {
                    self.register_binding_taint(symbol, taint);
                }
                if let Some(taint) = closure_taint {
                    self.closure_binding_taints.insert(symbol, taint);
                }
            }
            StmtKind::If(item) => {
                let _ = self.walk_expr(&item.condition, module, env);
                // A token is only consumed after an `if` when it was consumed
                // on the taken branch and on the fallthrough path.
                let pending_before = self.pending.clone();
                self.walk_nested_statement(&item.then_branch, module, env, depth + 1);
                let pending_then = std::mem::replace(&mut self.pending, pending_before.clone());
                if let Some(branch) = &item.else_branch {
                    self.walk_nested_statement(branch, module, env, depth + 1);
                }
                let pending_else = std::mem::take(&mut self.pending);
                self.pending = pending_then;
                self.pending.extend(pending_else);
            }
            StmtKind::While(item) => {
                let _ = self.walk_expr(&item.condition, module, env);
                // The body may run zero times: tokens awaited inside the body
                // stay pending on the fallthrough path.
                self.walk_loop_body(&item.body, module, env, depth);
            }
            StmtKind::DoWhile(item) => {
                self.walk_nested_statement(&item.body, module, env, depth + 1);
                let _ = self.walk_expr(&item.condition, module, env);
            }
            StmtKind::For(item) => {
                let active_using = self.active_using;
                if let Some(target) = &item.init {
                    self.walk_for_target(target, module, env, depth);
                }
                if let Some(condition) = &item.condition {
                    let _ = self.walk_expr(condition, module, env);
                }
                if let Some(update) = &item.update {
                    let _ = self.walk_expr(update, module, env);
                }
                self.walk_loop_body(&item.body, module, env, depth);
                self.active_using = active_using;
            }
            StmtKind::ForIn(item) => {
                let active_using = self.active_using;
                self.walk_for_target(&item.target, module, env, depth);
                let _ = self.walk_expr(&item.iterable, module, env);
                self.walk_loop_body(&item.body, module, env, depth);
                self.active_using = active_using;
            }
            StmtKind::ForOf(item) => {
                let active_using = self.active_using;
                self.walk_for_target(&item.target, module, env, depth);
                let _ = self.walk_expr(&item.iterable, module, env);
                self.walk_loop_body(&item.body, module, env, depth);
                self.active_using = active_using;
            }
            StmtKind::Return(item) => {
                if let Some(ReturnValue::Expr(expr)) = &item.value {
                    let taint = self.walk_expr(expr, module, env);
                    if let Some(taint) = taint.and_then(|taint| self.live_taint(&taint)) {
                        if self.origin_inside_current_function(taint.origin) {
                            self.report_escape(
                                item.span,
                                &taint,
                                "await this promise before returning from the scoped block",
                            );
                        } else {
                            self.record_closure_return(&taint);
                        }
                    }
                }
            }
            StmtKind::Throw(item) => {
                let _ = self.walk_expr(&item.value, module, env);
            }
            StmtKind::Try(item) => {
                let _ = self.walk_block(&item.body, module, env, depth + 1, false);
                for catch in &item.catches {
                    if let Some(guard) = &catch.guard {
                        let _ = self.walk_expr(guard, module, env);
                    }
                    let _ = self.walk_block(&catch.body, module, env, depth + 1, false);
                }
                if let Some(finally) = &item.finally {
                    let _ = self.walk_block(finally, module, env, depth + 1, false);
                }
            }
            StmtKind::Expr {
                expr,
                has_semicolon,
            } => {
                let taint = self.walk_expr(expr, module, env);
                if let Some(taint) = taint.and_then(|taint| self.live_taint(&taint)) {
                    if is_tail && !has_semicolon {
                        if self.origin_inside_current_function(taint.origin) {
                            self.report_escape(
                                expr.span,
                                &taint,
                                "await this promise before returning from the scoped block",
                            );
                        } else {
                            self.record_closure_return(&taint);
                        }
                    } else if !is_assignment_expr(expr) {
                        self.report_discard(expr.span, &taint);
                    }
                }
            }
            StmtKind::Decl(declaration) => self.walk_declaration(declaration, module, env, depth),
            StmtKind::TypeAlias(_) | StmtKind::Break(_) | StmtKind::Continue(_) => {}
        }
    }

    /// Walk a loop body conservatively: tokens consumed inside the body are
    /// not definitely consumed after the loop because the body may run zero
    /// times.
    fn walk_loop_body(
        &mut self,
        body: &Statement,
        module: ModuleId,
        env: &super::LexicalEnv,
        depth: usize,
    ) {
        let pending_before = self.pending.clone();
        self.walk_nested_statement(body, module, env, depth + 1);
        self.pending.extend(pending_before);
    }

    fn walk_for_target(
        &mut self,
        target: &ForTarget,
        module: ModuleId,
        env: &super::LexicalEnv,
        _depth: usize,
    ) {
        match target {
            ForTarget::Expr(expr) => {
                let _ = self.walk_expr(expr, module, env);
            }
            ForTarget::Variable(variable) if variable.kind == VariableKind::Using => {
                let Some(symbol) = binding_symbol(self.analyzer.analysis, &variable.pattern) else {
                    return;
                };
                let block = self.current_block();
                self.binding_block.insert(symbol, block);
                self.binding_span.insert(symbol, variable.span);
                self.using_bindings.insert(
                    symbol,
                    UsingBinding {
                        declaration: variable.span,
                        depth: self.blocks[block.0].depth,
                        block,
                    },
                );
                self.active_using += 1;
            }
            ForTarget::Variable(_) => {}
        }
    }

    fn install_provides(
        &self,
        statement: &Statement,
        symbol: SymbolId,
        env: &mut super::LexicalEnv,
    ) {
        for annotation in &statement.annotations {
            if !crate::is_std_macro_annotation(self.analyzer.analysis, annotation, "Provide") {
                continue;
            }
            let Some(CapabilityAnnotation::Provide { keys }) = self
                .analyzer
                .checked
                .capability_annotations
                .get(&annotation.span)
            else {
                continue;
            };
            for key in keys {
                env.offers.insert(key.clone(), super::Offer { symbol });
            }
        }
    }

    // ---------------------------------------------------------------------
    // Declarations
    // ---------------------------------------------------------------------

    fn walk_declaration(
        &mut self,
        declaration: &Declaration,
        module: ModuleId,
        env: &mut super::LexicalEnv,
        depth: usize,
    ) {
        match declaration {
            Declaration::Function(function) => {
                self.walk_function(function, module, env, depth);
            }
            Declaration::Class(class) => self.walk_class(class, module, env, depth),
            Declaration::Namespace(namespace) => {
                for item in &namespace.items {
                    if let NamespaceItem::Statement(statement) = item {
                        let mut nested = env.clone();
                        self.walk_statement(statement, module, &mut nested, depth, false);
                    }
                }
            }
            Declaration::DeclareGlobal(global) => {
                let mut nested = env.clone();
                for statement in &global.statements {
                    self.walk_statement(statement, module, &mut nested, depth, false);
                }
            }
            _ => {}
        }
    }

    fn walk_function(
        &mut self,
        function: &FunctionDeclaration,
        module: ModuleId,
        env: &super::LexicalEnv,
        depth: usize,
    ) {
        if let Some(body) = &function.body {
            let returned = self.walk_block(body, module, env, depth + 1, true);
            if let (Some(name), Some(taint)) = (&function.name, returned) {
                if let Some(symbol) = self.analyzer.analysis.span_refs.get(&name.span).copied() {
                    self.closure_binding_taints.insert(symbol, taint);
                }
            }
        }
    }

    fn walk_class(
        &mut self,
        class: &ClassDeclaration,
        module: ModuleId,
        env: &super::LexicalEnv,
        depth: usize,
    ) {
        for member in &class.members {
            match member {
                ClassMember::Field {
                    default: Some(init),
                    ..
                } => {
                    let _ = self.walk_expr(init, module, env);
                }
                ClassMember::Method {
                    body: Some(body), ..
                }
                | ClassMember::Constructor {
                    body: Some(body), ..
                }
                | ClassMember::Getter {
                    body: Some(body), ..
                }
                | ClassMember::Setter {
                    body: Some(body), ..
                } => {
                    let _ = self.walk_block(body, module, env, depth + 1, true);
                }
                ClassMember::StaticBlock { body, .. } => {
                    let _ = self.walk_block(body, module, env, depth + 1, false);
                }
                _ => {}
            }
        }
    }

    /// Walk a binding initializer, recording the static array slot of each
    /// element of an array literal so indexed awaits can select one element.
    pub(super) fn walk_initializer(
        &mut self,
        expr: &Expr,
        module: ModuleId,
        env: &super::LexicalEnv,
    ) -> Option<super::Taint> {
        if let ExprKind::Array(elements) = &Self::peel(expr).kind {
            let mut acc: Option<super::Taint> = None;
            for (index, element) in elements.iter().enumerate() {
                let Some(element) = element else {
                    continue;
                };
                let taint = self.walk_expr(&element.expr, module, env);
                if let Some(taint) = &taint {
                    for token in &taint.tokens {
                        self.token_slots.insert(token.id, Some(index as i64));
                    }
                }
                acc = Self::merge(acc, taint);
            }
            return acc;
        }
        self.walk_expr(expr, module, env)
    }
}

pub(super) fn is_assignment_expr(expr: &Expr) -> bool {
    matches!(ScopedPromisePass::peel(expr).kind, ExprKind::Assign { .. })
}
