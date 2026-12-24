//! Resolver statement submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn resolve_loop_body(&mut self, body: &Statement) {
        let context = self.context();
        self.push_context(Context {
            break_allowed: true,
            continue_allowed: true,
            ..context
        });
        self.loop_exit_refinements.push(None);
        self.resolve_statement(body, false);
        if let Some(Some(exits)) = self.loop_exit_refinements.pop() {
            self.join_nullish_refinements(exits);
        }
        self.pop_context();
    }

    pub(in crate::resolve) fn record_loop_exit_refinements(&mut self) {
        if let Some(previous) = self.loop_exit_refinements.pop() {
            let state = self.nullish_refinements.clone();
            let merged = match previous {
                Some(previous) => self.joined_nullish_refinements(previous, &state),
                None => state,
            };
            self.loop_exit_refinements.push(Some(merged));
        }
    }

    pub(in crate::resolve) fn resolve_try(&mut self, try_statement: &TryStatement) {
        let Some(finally_body) = &try_statement.finally_body else {
            self.resolve_try_and_catches(try_statement);
            return;
        };

        let context = self.context();
        let catch_count = self.catch_scopes.len();
        let catch_start = catch_count.saturating_sub(context.catch_depth);
        let pending_catches = self.catch_scopes[catch_start..]
            .iter()
            .map(|scope| CatchScope {
                handlers: scope.handlers.clone(),
                ..CatchScope::default()
            })
            .collect::<Vec<_>>();
        self.catch_scopes.extend(pending_catches);
        let tracks_effects =
            self.begin_promise_effects(None, try_statement.span, !self.promise_effects.is_empty());
        let return_promise_type =
            context
                .return_promise_type
                .zip(context.return_type)
                .map(|(_, value)| {
                    let error = self.intern_type(StaticType::Unknown);
                    self.intern_type(StaticType::Promise { value, error })
                });
        self.push_context(Context {
            return_promise_type,
            ..context
        });
        self.resolve_try_and_catches(try_statement);
        self.pop_context();
        let pending_effects =
            tracks_effects.then(|| self.promise_effects.pop().expect("try effect frame exists"));
        let pending_catches = self.catch_scopes.split_off(catch_count);

        self.resolve_block(finally_body);
        if self.callable_body_flow(&finally_body.statements, false) == BlockFlow::Returns {
            return;
        }

        for (scope, pending) in self.catch_scopes[catch_start..]
            .iter_mut()
            .zip(pending_catches)
        {
            scope.seen_errors.extend(pending.seen_errors);
            scope.unknown_errors |= pending.unknown_errors;
        }
        if let Some(pending) = pending_effects {
            if pending.unknown_awaited_error {
                self.record_unknown_promise_error();
            }
            self.record_awaited_errors(pending.inferred_errors);
        }
    }

    pub(in crate::resolve) fn resolve_try_and_catches(&mut self, try_statement: &TryStatement) {
        let (seen_errors, unknown_errors) = if try_statement.catch_clauses.is_empty() {
            self.resolve_block(&try_statement.body);
            (Vec::new(), false)
        } else {
            let catch_scope = self.catch_scope_for_clauses(&try_statement.catch_clauses);
            let context = self.context();
            self.push_context(Context {
                catch_depth: context.catch_depth + 1,
                ..context
            });
            self.catch_scopes.push(catch_scope);
            self.resolve_block(&try_statement.body);
            let scope = self.catch_scopes.pop().unwrap_or_default();
            self.pop_context();
            (scope.seen_errors, scope.unknown_errors)
        };
        if let Some(first_catch) = try_statement.catch_clauses.first() {
            if seen_errors.is_empty() && !unknown_errors {
                self.diagnostics.push(Diagnostic::error_with_code(
                    first_catch.span,
                    "catch-without-rejection",
                    "`catch` requires a possible Promise rejection in the `try` block; use `finally` when no rejection can occur",
                ));
            }
        }
        let mut remaining_errors = seen_errors.clone();

        for (index, catch_clause) in try_statement.catch_clauses.iter().enumerate() {
            if catch_clause.parameter.is_none() && index + 1 != try_statement.catch_clauses.len() {
                self.diagnostics.push(Diagnostic::error(
                    catch_clause.span,
                    "a catch-all clause must be the last catch clause",
                ));
            }

            let mut type_nodes = Vec::new();
            let catch_all = catch_clause.parameter.as_ref().is_none_or(|parameter| {
                let mut catch_all = parameter.type_node.is_none();
                if let Some(type_node) = &parameter.type_node {
                    type_nodes.push(type_node.clone());
                    catch_all = false;
                }
                if let Some(pattern) = &parameter.pattern {
                    catch_all &= collect_catch_pattern_type_nodes(pattern, &mut type_nodes);
                }
                catch_all
            });
            let pattern_types = type_nodes
                .iter()
                .filter_map(|type_node| self.static_type_for_annotation(type_node))
                .collect::<Vec<_>>();
            let matched_errors = if catch_all {
                remaining_errors.clone()
            } else {
                remaining_errors
                    .iter()
                    .copied()
                    .filter(|error| {
                        pattern_types
                            .iter()
                            .any(|pattern| self.static_types_compatible(*pattern, *error))
                    })
                    .collect::<Vec<_>>()
            };
            if !seen_errors.is_empty() || unknown_errors {
                self.flow_catch_handlers.insert(
                    catch_clause,
                    CatchHandler {
                        catch_all,
                        types: pattern_types,
                    },
                );
            }
            let inferred_catch_error = self.inferred_catch_error_type(&matched_errors);

            self.push_scope();
            if let Some(parameter) = &catch_clause.parameter {
                if let Some(pattern) = &parameter.pattern {
                    self.resolve_pattern_types(pattern);
                    self.declare_catch_pattern(pattern);
                    self.apply_catch_pattern_types(pattern, inferred_catch_error);
                } else if !parameter.name.name.is_empty() {
                    self.declare(&parameter.name, BindingKind::Const, true);
                    self.set_binding_type(&parameter.name.name, inferred_catch_error);
                }
                if let Some(type_node) = &parameter.type_node {
                    self.resolve_type_node(type_node);
                    let type_id = self.static_type_for_annotation(type_node);
                    self.set_binding_type(&parameter.name.name, type_id);
                }
                if let Some(guard) = &parameter.guard {
                    self.resolve_expression(guard);
                }
                if parameter.guard.is_none() {
                    if catch_all {
                        remaining_errors.clear();
                    } else {
                        remaining_errors.retain(|error| !matched_errors.contains(error));
                    }
                }
            }
            self.resolve_block(&catch_clause.body);
            self.pop_scope();
        }
    }

    pub(in crate::resolve) fn catch_scope_for_clauses(
        &mut self,
        clauses: &[CatchClause],
    ) -> CatchScope {
        let mut handlers = Vec::new();
        for clause in clauses {
            let Some(parameter) = &clause.parameter else {
                handlers.push(CatchHandler {
                    catch_all: true,
                    types: Vec::new(),
                });
                continue;
            };
            if parameter.guard.is_some() {
                continue;
            }
            let mut type_nodes = Vec::new();
            let mut catch_all = parameter.type_node.is_none();
            if let Some(type_node) = &parameter.type_node {
                type_nodes.push(type_node.clone());
            }
            if let Some(pattern) = &parameter.pattern {
                catch_all &= collect_catch_pattern_type_nodes(pattern, &mut type_nodes);
            }
            let types = type_nodes
                .iter()
                .filter_map(|type_node| self.static_type_for_annotation(type_node))
                .collect::<Vec<_>>();
            handlers.push(CatchHandler { catch_all, types });
        }
        CatchScope {
            handlers,
            seen_errors: Vec::new(),
            unknown_errors: false,
        }
    }

    pub(in crate::resolve) fn inferred_catch_error_type(
        &mut self,
        errors: &[usize],
    ) -> Option<usize> {
        let mut seen = HashSet::new();
        let errors = errors
            .iter()
            .copied()
            .filter(|error| {
                seen.insert(*error)
                    && !matches!(
                        self.types.get(*error),
                        Some(StaticType::Never | StaticType::Unknown)
                    )
            })
            .collect::<Vec<_>>();
        (!errors.is_empty()).then(|| self.intern_union(errors))
    }

    pub(in crate::resolve) fn apply_catch_pattern_types(
        &mut self,
        pattern: &Pattern,
        inferred_error: Option<usize>,
    ) {
        match &pattern.kind {
            PatternKind::Binding(identifier) => {
                self.set_binding_type(&identifier.name, inferred_error);
            }
            PatternKind::Type {
                type_node,
                binding: Some(identifier),
                ..
            } => {
                let type_id = self.static_type_for_annotation(type_node);
                self.set_binding_type(&identifier.name, type_id);
            }
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.apply_catch_pattern_types(alternative, inferred_error);
                }
            }
            _ => {}
        }
    }

    pub(in crate::resolve) fn declare_catch_pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Binding(identifier)
            | PatternKind::Type {
                binding: Some(identifier),
                ..
            } => self.declare_catch_binding(identifier),
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.declare_catch_pattern(alternative);
                }
            }
            _ => {}
        }
    }
}
