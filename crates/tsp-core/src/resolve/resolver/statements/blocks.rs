//! Resolver statement submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn resolve_block(&mut self, block: &BlockStatement) {
        self.resolve_block_with_refinements(block, false);
    }

    pub(in crate::resolve) fn resolve_block_with_refinements(
        &mut self,
        block: &BlockStatement,
        propagate: bool,
    ) {
        self.push_scope();
        let tracks_effects =
            self.begin_promise_effects(None, block.span, self.context().await_allowed);
        if tracks_effects {
            self.push_context(Context {
                catch_depth: 0,
                ..self.context()
            });
        }
        self.predeclare_scope_bindings(&block.statements);
        self.resolve_statement_list(&block.statements, false);
        if tracks_effects {
            self.pop_context();
            let unknown = self
                .promise_effects
                .last()
                .is_some_and(|frame| frame.unknown_awaited_error);
            let error = self.finish_promise_effects();
            if unknown {
                self.record_unknown_promise_error();
            }
            if let Some(error) = error {
                let mut members = Vec::new();
                self.collect_promise_error_members(error, &mut members, &mut HashSet::new());
                self.record_awaited_errors(members);
            }
        }
        if propagate {
            let id = self.scopes.pop().expect("block scope exists").id;
            self.nullish_refinements
                .retain(|(scope, _), _| *scope != id);
        } else {
            self.pop_scope();
        }
    }

    pub(in crate::resolve) fn resolve_match_arm_block(&mut self, block: &BlockStatement) {
        self.push_scope();
        self.predeclare_scope_bindings(&block.statements);
        self.resolve_statement_list(&block.statements, false);
        if let Some(Statement {
            kind: StatementKind::Expression(tail),
            ..
        }) = block.statements.last()
        {
            if !tail.has_semicolon {
                self.cache_flow_expression_type(&tail.expression);
            }
        }
        self.pop_scope();
    }
}
