//! Resolver statement submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn current_scope_contains(&self, name: &str) -> bool {
        self.scopes
            .last()
            .is_some_and(|scope| scope.values.contains_key(name))
    }

    pub(in crate::resolve) fn context(&self) -> Context {
        *self.contexts.last().expect("context exists")
    }

    pub(in crate::resolve) fn push_context(&mut self, context: Context) {
        self.contexts.push(context);
    }

    pub(in crate::resolve) fn pop_context(&mut self) {
        self.contexts.pop();
    }

    pub(in crate::resolve) fn push_class_context(
        &mut self,
        name: &str,
        readonly_initialization: bool,
        is_static: bool,
        is_constructor: bool,
    ) {
        self.class_contexts.push(ClassContext {
            name: name.to_owned(),
            readonly_initialization,
            outer_scope_count: self.scopes.len(),
            is_static,
            is_constructor,
        });
    }

    pub(in crate::resolve) fn pop_class_context(&mut self) {
        self.class_contexts.pop();
    }

    pub(in crate::resolve) fn class_context(&self) -> Option<&ClassContext> {
        self.class_contexts.last()
    }

    pub(in crate::resolve) fn is_ambient_statement(&self, statement: &Statement) -> bool {
        self.declaration_file
            || self
                .ambient_spans
                .contains(&(statement.span.start, statement.span.end))
    }

    pub(in crate::resolve) fn with_reachable_effects<T>(
        &mut self,
        reachable: bool,
        resolve: impl FnOnce(&mut Self) -> T,
    ) -> T {
        if reachable {
            return resolve(self);
        }
        let effects = std::mem::take(&mut self.promise_effects);
        let catches = std::mem::take(&mut self.catch_scopes);
        let result = resolve(self);
        self.catch_scopes = catches;
        self.promise_effects = effects;
        result
    }

    pub(in crate::resolve) fn resolve_statement_list(
        &mut self,
        statements: &[Statement],
        is_module_scope: bool,
    ) {
        let mut macros = Vec::new();
        let mut remaining = statements.iter().filter(|statement| {
            let declaration = match &statement.kind {
                StatementKind::Export(ExportDeclaration {
                    kind: ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner),
                    ..
                }) => &inner.kind,
                other => other,
            };
            if matches!(declaration, StatementKind::Macro(decl) if decl.return_type.is_none() && !decl.body.span.is_empty()) {
                macros.push(*statement);
                false
            } else {
                true
            }
        }).peekable();
        while let Some(statement) = remaining.next() {
            self.resolve_statement(statement, is_module_scope);
            if remaining.peek().is_some()
                && (!self.promise_effects.is_empty() || !self.catch_scopes.is_empty())
                && self.callable_body_flow(std::slice::from_ref(statement), false)
                    == BlockFlow::Returns
            {
                self.with_reachable_effects(false, |resolver| {
                    for unreachable in remaining {
                        resolver.resolve_statement(unreachable, is_module_scope);
                    }
                });
                break;
            }
        }
        for statement in macros {
            self.resolve_statement(statement, is_module_scope);
        }
    }
}
