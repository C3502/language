//! Declaration checking, function bodies, and declaration symbol lookup.

use tsp_diagnostics::Severity;
use tsp_syntax::ast::{
    Declaration, FunctionDeclaration, Ident, NamespaceDeclaration, NamespaceItem, QualifiedName,
    Statement, StmtKind,
};

use super::super::{GeneratorContext, ReturnContext, TypeChecker};
use super::vars::block_returns;
use super::BodySpec;
use crate::ty::arena::TypeId;
use crate::ty::lower::TypeEnv;

impl<'a> TypeChecker<'a> {
    /// Walks the declaration containers in which macros can be evaluated.
    pub(crate) fn check_macro_statement(&mut self, statement: &Statement) {
        let StmtKind::Decl(declaration) = &statement.kind else {
            return;
        };
        match declaration.as_ref() {
            Declaration::Macro(mac) => {
                if let Some(body) = &mac.body {
                    let symbol = self.declaration_symbol(&mac.name);
                    let base_scope =
                        symbol.map_or(self.module_scope, |id| self.symbol_binding_scope(id));
                    let type_start = self.world.diagnostics.len();
                    let check_start = self.result.diagnostics.len();
                    self.macro_body_depth += 1;
                    self.check_body(BodySpec {
                        type_params: &mac.type_params,
                        params: &mac.params,
                        return_type: mac.return_type.as_ref(),
                        body,
                        is_async: mac.is_async,
                        is_constructor: false,
                        fixed_body_return: None,
                        base_scope,
                        class_context: None,
                        is_generator: false,
                        declared_span: Some(mac.span),
                        with_effects: &[],
                    });
                    self.macro_body_depth -= 1;
                    if let Some(symbol) = symbol {
                        let has_body_errors = self
                            .world
                            .diagnostics
                            .iter()
                            .skip(type_start)
                            .chain(self.result.diagnostics.iter().skip(check_start))
                            .any(|diagnostic| diagnostic.severity == Severity::Error);
                        if has_body_errors {
                            self.result.invalid_macro_bodies.insert(symbol);
                        }
                    }
                }
            }
            Declaration::Namespace(namespace) => {
                self.check_namespace(namespace, Self::check_macro_statement);
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // Declarations and bodies
    // ------------------------------------------------------------------

    pub(super) fn check_declaration(&mut self, declaration: &Declaration) {
        match declaration {
            Declaration::Function(function) => {
                self.check_forward_placement(&function.annotations);
                self.check_function_declaration(function);
            }
            Declaration::Class(class) => self.check_class_declaration(class),
            Declaration::Interface(interface) => self.check_interface_declaration(interface),
            Declaration::Namespace(namespace) => {
                self.check_forward_placement(&namespace.annotations);
                self.check_namespace(namespace, Self::check_statement);
            }
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    self.check_statement(statement);
                }
            }
            Declaration::Effect(effect) => self.check_forward_placement(&effect.annotations),
            Declaration::Enum(declaration) => {
                self.check_forward_placement(&declaration.annotations)
            }
            Declaration::TypeBlock(declaration) => {
                self.check_forward_placement(&declaration.annotations);
            }
            Declaration::Annotation(declaration) => {
                self.check_forward_placement(&declaration.annotations);
            }
            Declaration::Macro(declaration) => {
                self.check_forward_placement(&declaration.annotations)
            }
        }
    }

    fn check_namespace(
        &mut self,
        namespace: &NamespaceDeclaration,
        check: fn(&mut Self, &Statement),
    ) {
        let Some(symbol) = self.namespace_symbol(&namespace.name) else {
            return;
        };
        let Some(scope) = self.analysis.symbols.symbol(symbol).namespace_scope else {
            return;
        };
        let saved_scope = std::mem::replace(&mut self.module_scope, scope);
        self.push_env(TypeEnv::new(scope));
        self.push_locals();
        for item in &namespace.items {
            match item {
                NamespaceItem::Statement(statement) => check(self, statement),
                NamespaceItem::Import(import) => {
                    self.check_forward_placement(&import.annotations);
                    self.check_macro_annotations("ImportDeclaration", &import.annotations);
                }
                NamespaceItem::Export(export) => {
                    self.check_forward_placement(&export.annotations);
                    self.check_macro_annotations("ExportDeclaration", &export.annotations);
                }
            }
        }
        self.pop_locals();
        self.pop_env();
        self.module_scope = saved_scope;
    }

    pub(super) fn check_function_declaration(&mut self, function: &FunctionDeclaration) {
        let Some(body) = &function.body else {
            return;
        };
        let symbol = function
            .name
            .as_ref()
            .and_then(|name| self.declaration_symbol(name));
        let base_scope = symbol
            .map(|symbol| self.symbol_binding_scope(symbol))
            .unwrap_or_else(|| self.current_env_scope());
        self.check_body(BodySpec {
            type_params: &function.type_params,
            params: &function.params,
            return_type: function.return_type.as_ref(),
            body,
            is_async: function.is_async,
            is_constructor: false,
            fixed_body_return: None,
            base_scope,
            class_context: None,
            is_generator: function.is_generator,
            declared_span: Some(function.span),
            with_effects: &function.with_effects,
        });
        if let Some(symbol) = symbol {
            let callable = self.function_value_type(symbol);
            self.record_binding(Some(symbol), callable);
        }
    }

    /// Infers a same-module unannotated function before its declaration is
    /// reached by the statement-order checker.
    pub(crate) fn ensure_function_body_checked(&mut self, function: &FunctionDeclaration) {
        let Some(body) = &function.body else {
            return;
        };
        if function.return_type.is_some() || self.world.body_returns.contains_key(&function.span) {
            return;
        }
        let symbol = function
            .name
            .as_ref()
            .and_then(|name| self.declaration_symbol(name));
        let base_scope = symbol
            .map(|symbol| self.symbol_binding_scope(symbol))
            .unwrap_or_else(|| self.current_env_scope());
        self.check_body(BodySpec {
            type_params: &function.type_params,
            params: &function.params,
            return_type: None,
            body,
            is_async: function.is_async,
            is_constructor: false,
            fixed_body_return: None,
            base_scope,
            class_context: None,
            is_generator: function.is_generator,
            declared_span: Some(function.span),
            with_effects: &function.with_effects,
        });
    }

    /// Checks a function-like body: lowers and binds parameters, checks the
    /// block, infers or validates the return type, and restores checker state.
    pub(super) fn check_body(&mut self, spec: BodySpec<'_>) -> TypeId {
        if let Some(span) = spec.declared_span {
            if self.checked_bodies.contains(&span) {
                return self
                    .world
                    .body_returns
                    .get(&span)
                    .copied()
                    .unwrap_or(TypeId::UNKNOWN);
            }
            if !self.in_progress_bodies.insert(span) {
                return self
                    .world
                    .body_returns
                    .get(&span)
                    .copied()
                    .unwrap_or(TypeId::UNKNOWN);
            }
        }
        let saved_classes = match spec.class_context.clone() {
            Some(context) => std::mem::replace(&mut self.classes, vec![context]),
            None => std::mem::take(&mut self.classes),
        };
        let saved_trailing = self.in_trailing_closure;
        self.in_trailing_closure = false;
        let (saved_narrowed, saved_mutations) = self.begin_nested_narrowing();
        let saved_yields = std::mem::take(&mut self.match_yields);
        let saved_initialized = self.initialized_snapshot();

        let scope = if spec.type_params.is_empty() {
            spec.base_scope
        } else {
            self.type_scope_for_params(spec.type_params, spec.base_scope)
        };
        let env = TypeEnv::new(scope);
        self.push_env(env.clone());
        self.push_locals();
        // Body checking can be reached before a call-site has instantiated
        // this declaration. Record its own generic bounds here so assignments
        // and returns inside the body can compare against the declared upper
        // bounds.
        self.record_generic_bounds(spec.type_params, &env);
        // Row variables declared by this callable's trailing `with` clause
        // satisfy calls whose effect row still mentions them.
        let mut row_vars = Vec::new();
        if !spec.with_effects.is_empty() {
            let mut throws = TypeId::NEVER;
            let mut injects = Vec::new();
            crate::ty::lower::TypeLowerer::new(self.analysis, self.world).merge_with_effects(
                spec.with_effects,
                &env,
                &mut throws,
                &mut injects,
                &mut row_vars,
            );
        }
        let saved_row_vars = std::mem::replace(&mut self.current_row_vars, row_vars);

        let this_type = spec.class_context.as_ref().map(|context| context.this_type);
        let bases: Vec<_> = spec
            .params
            .iter()
            .map(|param| {
                param.ty.as_ref().map(|ty| {
                    let base = self.lower_type_in(ty, &env);
                    this_type.map_or(base, |this_type| self.replace_this(base, this_type))
                })
            })
            .collect();
        for (param, base) in spec.params.iter().zip(&bases) {
            let ty = self.parameter_binding_type(param, base.unwrap_or(TypeId::UNKNOWN));
            self.predeclare_parameter(param, ty);
        }
        // Parameter defaults are evaluated before the callable body and do
        // not inherit an enclosing async context.
        self.with_sync_await_context(|checker| {
            for (param, base) in spec.params.iter().zip(bases) {
                checker.check_parameter_default(param, base);
            }
        });

        let annotation = spec.return_type.map(|ty| {
            let lowered = self.lower_type_in(ty, &env);
            match this_type {
                Some(this_type) => self.replace_this(lowered, this_type),
                None => lowered,
            }
        });

        let (declared_return, body_return, generator_context) =
            if let Some(fixed) = spec.fixed_body_return {
                (fixed, fixed, None)
            } else if spec.is_generator {
                match annotation.and_then(|ty| self.generator_parts(ty)) {
                    Some((yield_type, return_type)) => (
                        annotation.unwrap_or(TypeId::UNKNOWN),
                        return_type,
                        Some(GeneratorContext {
                            yield_type,
                            infer_yield: false,
                            inferred_yields: Vec::new(),
                        }),
                    ),
                    None => (
                        annotation.unwrap_or(TypeId::UNKNOWN),
                        TypeId::UNKNOWN,
                        Some(GeneratorContext {
                            yield_type: TypeId::UNKNOWN,
                            infer_yield: true,
                            inferred_yields: Vec::new(),
                        }),
                    ),
                }
            } else {
                match (spec.is_async, annotation) {
                    (false, Some(annotation)) => (annotation, annotation, None),
                    (false, None) => (TypeId::UNKNOWN, TypeId::UNKNOWN, None),
                    (true, Some(annotation)) if self.is_promise_type(annotation) => {
                        (annotation, self.unwrap_promise(annotation), None)
                    }
                    (true, Some(annotation)) => {
                        let declared = self.wrap_promise(annotation);
                        (declared, annotation, None)
                    }
                    (true, None) => (TypeId::UNKNOWN, TypeId::UNKNOWN, None),
                }
            };

        self.returns.push(ReturnContext {
            body_return,
            is_constructor: spec.is_constructor,
            is_async: spec.is_async,
            inferred_returns: Vec::new(),
            generator: generator_context,
        });

        self.check_block(spec.body);
        let context = self.returns.pop().unwrap_or(ReturnContext {
            body_return,
            is_constructor: spec.is_constructor,
            is_async: spec.is_async,
            inferred_returns: Vec::new(),
            generator: None,
        });
        let final_return = if let Some(generator) = context.generator.as_ref() {
            let yielded = if generator.inferred_yields.is_empty() {
                generator.yield_type
            } else {
                self.arena_mut().union(&generator.inferred_yields)
            };
            let returned = if context.inferred_returns.is_empty() {
                if body_return == TypeId::UNKNOWN {
                    TypeId::VOID
                } else {
                    body_return
                }
            } else {
                self.arena_mut().union(&context.inferred_returns)
            };
            self.generator_type(yielded, returned)
        } else if body_return == TypeId::UNKNOWN {
            let result = if context.inferred_returns.is_empty() {
                TypeId::VOID
            } else {
                self.arena_mut().union(&context.inferred_returns)
            };
            if spec.is_async {
                self.wrap_promise(result)
            } else {
                result
            }
        } else {
            if !spec.is_constructor
                && body_return != TypeId::VOID
                && !self.accepts_no_return(body_return)
                && !block_returns(spec.body)
            {
                let wanted = self.display(body_return);
                self.error(
                    "E3063",
                    format!("not all code paths return a value of type `{wanted}`"),
                    spec.body.span,
                );
            }
            declared_return
        };

        self.pop_locals();
        self.pop_env();
        self.classes = saved_classes;
        self.in_trailing_closure = saved_trailing;
        self.finish_nested_narrowing(saved_narrowed, saved_mutations);
        self.restore_initialized(&saved_initialized);
        self.match_yields = saved_yields;
        self.current_row_vars = saved_row_vars;
        if let Some(span) = spec.declared_span {
            self.world.body_returns.insert(span, final_return);
            self.in_progress_bodies.remove(&span);
            self.checked_bodies.insert(span);
            if spec.is_generator {
                self.generator_return_types
                    .insert((self.module, span), final_return);
            }
        }
        final_return
    }

    /// Resolves a declaration name to its symbol, falling back to scope lookup
    /// for later overloads whose name span is not the symbol's declaration span.
    pub(crate) fn declaration_symbol(&self, name: &Ident) -> Option<crate::symbol::SymbolId> {
        self.symbol_at(name.span)
            .or_else(|| {
                self.analysis
                    .symbols
                    .lookup_value(self.module_scope, &name.name)
            })
            .or_else(|| {
                self.analysis
                    .symbols
                    .lookup_type(self.module_scope, &name.name)
            })
    }

    pub(super) fn namespace_symbol(&self, name: &QualifiedName) -> Option<crate::symbol::SymbolId> {
        let first = name.parts.first()?;
        let mut symbol = self
            .symbol_at(first.span)
            .or_else(|| {
                self.analysis
                    .symbols
                    .lookup_value(self.module_scope, &first.name)
            })
            .or_else(|| {
                self.analysis
                    .symbols
                    .lookup_type(self.module_scope, &first.name)
            })?;
        for part in name.parts.iter().skip(1) {
            symbol = self
                .analysis
                .symbols
                .lookup_member_in_namespace(symbol, &part.name)?;
        }
        Some(symbol)
    }
}
