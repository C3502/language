//! Statement and block traversal for capability scopes.

use std::collections::HashSet;

use tsp_syntax::ast::{BlockStmt, ForTarget, Statement, StmtKind};

use super::walk_symbols::binding_symbol;
use super::{Analyzer, EffectNode, LexicalEnv};
use crate::symbol::SymbolId;

impl Analyzer<'_> {
    pub(super) fn walk_block(
        &mut self,
        block: &BlockStmt,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        let mut env = env.clone();
        let mut locals = HashSet::new();
        for statement in &block.statements {
            self.walk_statement(
                statement,
                module,
                &mut env,
                &mut locals,
                owner,
                closure,
                depth,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn walk_statement(
        &mut self,
        statement: &Statement,
        module: crate::ModuleId,
        env: &mut LexicalEnv,
        locals: &mut HashSet<SymbolId>,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        match &statement.kind {
            StmtKind::Block(block) => {
                self.walk_block(block, module, env, owner, closure, depth + 1);
            }
            StmtKind::Variable(variable) => {
                if let Some(default) = &variable.default {
                    self.walk_expr(default, module, env, owner, closure, depth);
                }
                if variable.kind == tsp_syntax::ast::VariableKind::Using {
                    self.record_using(&variable.span, module);
                }
                let symbol = binding_symbol(self.analysis, &variable.pattern);
                if let Some(symbol) = symbol {
                    locals.insert(symbol);
                    self.decl_depths.insert(symbol, depth);
                    self.record_scoped_declaration(statement, variable, symbol, depth);
                }
                self.install_provides(statement, variable, symbol, env, locals, depth);
                if let Some(owner) = owner {
                    if let Some(symbol) = symbol {
                        if let Some(key) = self.injected_binding_key(statement, symbol) {
                            self.add_requirement(
                                owner,
                                key,
                                env,
                                module,
                                statement.id,
                                statement.span,
                                closure,
                                true,
                            );
                        }
                    }
                }
            }
            StmtKind::If(item) => {
                self.walk_expr(&item.condition, module, env, owner, closure, depth);
                self.walk_nested_statement(
                    &item.then_branch,
                    module,
                    env,
                    owner,
                    closure,
                    depth + 1,
                );
                if let Some(branch) = &item.else_branch {
                    self.walk_nested_statement(branch, module, env, owner, closure, depth + 1);
                }
            }
            StmtKind::While(item) => {
                self.walk_expr(&item.condition, module, env, owner, closure, depth);
                self.walk_nested_statement(&item.body, module, env, owner, closure, depth + 1);
            }
            StmtKind::DoWhile(item) => {
                self.walk_nested_statement(&item.body, module, env, owner, closure, depth + 1);
                self.walk_expr(&item.condition, module, env, owner, closure, depth);
            }
            StmtKind::For(item) => {
                if let Some(target) = &item.init {
                    self.walk_for_target(target, module, env, owner, closure, depth);
                }
                if let Some(condition) = &item.condition {
                    self.walk_expr(condition, module, env, owner, closure, depth);
                }
                if let Some(update) = &item.update {
                    self.walk_expr(update, module, env, owner, closure, depth);
                }
                self.walk_nested_statement(&item.body, module, env, owner, closure, depth + 1);
            }
            StmtKind::ForIn(item) => {
                self.walk_for_target(&item.target, module, env, owner, closure, depth);
                self.walk_expr(&item.iterable, module, env, owner, closure, depth);
                self.walk_nested_statement(&item.body, module, env, owner, closure, depth + 1);
            }
            StmtKind::ForOf(item) => {
                self.walk_for_target(&item.target, module, env, owner, closure, depth);
                self.walk_expr(&item.iterable, module, env, owner, closure, depth);
                self.walk_nested_statement(&item.body, module, env, owner, closure, depth + 1);
            }
            StmtKind::Return(item) => {
                if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &item.value {
                    self.walk_expr(expr, module, env, owner, closure, depth);
                    self.check_scoped_return(expr, env, module, depth, item.span);
                }
            }
            StmtKind::Throw(item) => {
                self.walk_expr(&item.value, module, env, owner, closure, depth);
            }
            StmtKind::Try(item) => {
                self.walk_block(&item.body, module, env, owner, closure, depth + 1);
                for catch in &item.catches {
                    if let Some(guard) = &catch.guard {
                        self.walk_expr(guard, module, env, owner, closure, depth);
                    }
                    self.walk_block(&catch.body, module, env, owner, closure, depth + 1);
                }
                if let Some(finally) = &item.finally {
                    self.walk_block(finally, module, env, owner, closure, depth + 1);
                }
            }
            StmtKind::Expr { expr, .. } => {
                self.walk_expr(expr, module, env, owner, closure, depth);
            }
            StmtKind::Decl(declaration) => {
                self.walk_declaration(declaration, module, env, owner, closure, depth);
            }
            StmtKind::TypeAlias(_) | StmtKind::Break(_) | StmtKind::Continue(_) => {}
        }
    }

    pub(super) fn walk_nested_statement(
        &mut self,
        statement: &Statement,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        let mut nested = env.clone();
        let mut locals = HashSet::new();
        self.walk_statement(
            statement,
            module,
            &mut nested,
            &mut locals,
            owner,
            closure,
            depth,
        );
    }

    pub(super) fn walk_for_target(
        &mut self,
        target: &ForTarget,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        match target {
            ForTarget::Variable(declaration) => {
                if declaration.kind == tsp_syntax::ast::VariableKind::Using {
                    self.record_using(&declaration.span, module);
                }
            }
            ForTarget::Expr(expr) => {
                self.walk_expr(expr, module, env, owner, closure, depth);
            }
        }
    }

    fn record_using(&mut self, span: &tsp_diagnostics::Span, module: crate::ModuleId) {
        self.using_modules.insert(module);
        self.using_spans.entry(module).or_default().push(*span);
    }
}
