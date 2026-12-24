//! Resolver statement submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn resolve_statement(
        &mut self,
        statement: &Statement,
        is_module_scope: bool,
    ) {
        let ambient = self.is_ambient_statement(statement);
        match &statement.kind {
            StatementKind::Import(import) => {
                if !is_module_scope {
                    self.diagnostics.push(Diagnostic::error(
                        statement.span,
                        "import declarations are only allowed at module top level",
                    ));
                }
                self.initialize_import(import);
            }
            StatementKind::Export(export) => {
                if !is_module_scope {
                    self.diagnostics.push(Diagnostic::error(
                        statement.span,
                        "export declarations are only allowed at module top level",
                    ));
                    return;
                }
                self.resolve_export(export);
            }
            StatementKind::Function(function) => {
                if !function.name.name.is_empty()
                    && !self.current_scope_contains(&function.name.name)
                {
                    self.declare_function(function);
                }
                self.check_function_overload(function);
                let inferred_return = self.resolve_function(function, ambient);
                if is_module_scope {
                    self.capture_function_semantics(function, inferred_return);
                }
            }
            StatementKind::Class(class) => {
                if !class.name.name.is_empty() {
                    self.ensure_declared_initialized(&class.name, BindingKind::Class);
                }
                self.resolve_class(class, ambient);
                if is_module_scope {
                    self.capture_class_semantics(class);
                }
            }
            StatementKind::Enum(enum_declaration) => {
                if self.enum_category(enum_declaration, None).has_value() {
                    self.ensure_declared_initialized(&enum_declaration.name, BindingKind::Enum);
                }
                self.resolve_enum(enum_declaration);
            }
            StatementKind::Interface(interface) => {
                let owner = self
                    .canonical_type_name(&interface.name.name)
                    .map(str::to_owned)
                    .unwrap_or_else(|| self.declaration_canonical_name(&interface.name.name));
                self.push_scope();
                self.resolve_type_parameters_with_receiver_defaults(
                    &interface.type_parameters,
                    true,
                );
                let duplicates = crate::validation::interface_overload_diagnostics(
                    interface,
                    |types, parameters| {
                        let parameters = self.parameter_contracts(parameters);
                        Some(self.function_signature(types, &parameters))
                    },
                );
                self.diagnostics.extend(duplicates);
                for parent in &interface.extends {
                    self.resolve_type_node(parent);
                }
                let parameter_constraints =
                    Self::type_parameter_constraint_map(&interface.type_parameters);
                for parent in &interface.extends {
                    let expanded_parent = self.expand_heritage_type_node(
                        parent,
                        &parameter_constraints,
                        &mut HashSet::new(),
                    );
                    if self
                        .expanded_intersection_constraints(&expanded_parent)
                        .is_none()
                    {
                        continue;
                    }
                    let mut constraints = Vec::new();
                    let mut invalid = false;
                    self.collect_object_interface_constraints(
                        parent,
                        &parameter_constraints,
                        &mut constraints,
                        &mut invalid,
                        false,
                    );
                    if invalid {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            parent.span,
                            "invalid-transparent-heritage",
                            "an interface may only extend intersection constraints that expand to ordinary object interfaces",
                        ));
                    }
                }
                let receiver =
                    self.member_instance_receiver(&owner, &interface.type_parameters, true);
                self.scopes.last_mut().expect("interface scope").receiver = Some(receiver);
                for member in &interface.members {
                    if let InterfaceMemberKind::Method(method)
                    | InterfaceMemberKind::Getter(method)
                    | InterfaceMemberKind::Setter(method) = &member.kind
                    {
                        if let Some(body) = &method.body {
                            self.push_scope();
                            self.bind_callable_type_parameters(&interface.type_parameters, None);
                            let receiver = self.member_instance_receiver(
                                &owner,
                                &interface.type_parameters,
                                true,
                            );
                            self.scopes
                                .last_mut()
                                .expect("interface method scope")
                                .receiver = Some(receiver);
                            let inferred_return = self.resolve_callable(
                                &method.type_parameters,
                                &method.parameters,
                                method.return_type.as_ref(),
                                Some((method.span, &body.statements)),
                                true,
                                method.is_async,
                                method.is_generator.then_some(method.span),
                                None,
                            );
                            if let (Some(inferred_return), Some(name)) =
                                (inferred_return, member_name_key(&method.name))
                            {
                                self.set_method_inferred_return(
                                    &interface.name.name,
                                    &name,
                                    false,
                                    method.span,
                                    inferred_return,
                                );
                            }
                            self.pop_scope();
                        } else if method.is_generator {
                            self.resolve_callable(
                                &method.type_parameters,
                                &method.parameters,
                                method.return_type.as_ref(),
                                None,
                                true,
                                method.is_async,
                                Some(method.span),
                                None,
                            );
                        } else {
                            self.resolve_interface_member_signature(method);
                        }
                    } else {
                        self.resolve_interface_member_types(member);
                    }
                }
                self.pop_scope();
            }
            StatementKind::TypeAlias(type_alias) => self.resolve_type_alias(type_alias),
            StatementKind::Namespace(namespace) => {
                if !self.namespace_declarations.contains_key(&namespace.span) {
                    let scope = self.scopes.last().expect("scope exists");
                    let local_scope = (self.scopes.len() > 2).then_some(scope.id);
                    self.collect_namespace_declaration(namespace, None, false, local_scope);
                    self.predeclare_statement_binding(statement);
                }
                if let Some(segment) = namespace.name.segments.first() {
                    self.ensure_declared_initialized(segment, BindingKind::Namespace);
                }
                let block = self
                    .namespace_declarations
                    .get(&namespace.span)
                    .map(|declaration| declaration.block.clone());
                self.push_scope();
                self.scopes
                    .last_mut()
                    .expect("scope exists")
                    .namespace_block = block;
                self.predeclare_scope_bindings(&namespace.body);
                self.resolve_statement_list(&namespace.body, true);
                self.resolve_export_lists(&namespace.body);
                self.pop_scope();
            }
            StatementKind::Annotation(annotation) => {
                self.declare(&annotation.name, BindingKind::Annotation, true);
                if let Some(constructor) = &annotation.constructor {
                    self.push_function_scope();
                    self.resolve_parameters(
                        &constructor.parameters,
                        None,
                        ParameterDefaults::Annotation,
                    );
                    self.pop_scope();
                }
            }
            StatementKind::Macro(macro_declaration) => {
                let previous = std::mem::replace(&mut self.in_macro_declaration, true);
                let inferred = self.resolve_callable(
                    &macro_declaration.type_parameters,
                    &macro_declaration.parameters,
                    macro_declaration.return_type.as_ref(),
                    (!ambient)
                        .then_some((macro_declaration.span, &macro_declaration.body.statements)),
                    false,
                    macro_declaration.is_async,
                    None,
                    None,
                );
                self.in_macro_declaration = previous;
                if let Some(inferred) = inferred {
                    if !self.valid_inferred_macro_return(inferred, true, &mut HashSet::new()) {
                        let display = self.format_static_type(inferred, true);
                        let message = if macro_declaration.is_async {
                            format!(
                                "inferred async macro return type `{display}` must be a Promise of an AST node, an AST node sequence, or void"
                            )
                        } else {
                            format!(
                                "inferred macro return type `{display}` must be an AST node, an AST node sequence, or void"
                            )
                        };
                        self.diagnostics.push(Diagnostic::error_with_code(
                            macro_declaration.name.span,
                            "macro-return-type",
                            message,
                        ));
                    } else if let Some(sites) = &mut self.editor_types {
                        sites.insert(EditorTypeSite::Return(macro_declaration.span), inferred);
                    }
                }
            }
            StatementKind::DeclareGlobal(declare_global) => {
                self.push_scope();
                for statement in &declare_global.body {
                    if !self.is_injected_global_interface(statement) {
                        self.predeclare_statement_binding(statement);
                    }
                }
                for statement in &declare_global.body {
                    self.resolve_statement(statement, true);
                }
                self.resolve_export_lists(&declare_global.body);
                self.pop_scope();
            }
            StatementKind::Variable(variable) => {
                self.resolve_variable(variable, ambient);
                if is_module_scope {
                    self.capture_variable_semantics(variable);
                }
            }
            StatementKind::Return(return_statement) => {
                if !self.context().returns_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        return_statement.span,
                        "`return` is only allowed inside a function or arrow function",
                    ));
                }
                if return_statement.argument.is_none() && self.context().return_value_required {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        return_statement.span,
                        "missing-return-value",
                        "a `return` statement in this function must produce a value",
                    ));
                }
                if let Some(argument) = &return_statement.argument {
                    let expected = self.context().return_type;
                    self.resolve_expression_with_expected(argument, expected);
                    self.check_return_assignable(argument);
                    self.cache_flow_expression_type(argument);
                }
            }
            StatementKind::If(if_statement) => {
                let (when_true, when_false) =
                    self.resolve_nullish_condition(&if_statement.condition);
                let truth = expression_boolean_literal(&if_statement.condition);
                self.nullish_refinements = when_true;
                self.with_reachable_effects(truth != Some(false), |resolver| {
                    resolver.resolve_statement(&if_statement.then_branch, false)
                });
                let then_state = std::mem::replace(&mut self.nullish_refinements, when_false);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.with_reachable_effects(truth != Some(true), |resolver| {
                        resolver.resolve_statement(else_branch, false)
                    });
                }
                if self.callable_body_flow(std::slice::from_ref(&*if_statement.then_branch), false)
                    != BlockFlow::Returns
                {
                    if if_statement.else_branch.as_deref().is_some_and(|branch| {
                        self.callable_body_flow(std::slice::from_ref(branch), false)
                            == BlockFlow::Returns
                    }) {
                        self.nullish_refinements = then_state;
                    } else {
                        self.join_nullish_refinements(then_state);
                    }
                }
            }
            StatementKind::While(while_statement) => {
                let (inside, outside) = self.resolve_nullish_condition(&while_statement.condition);
                self.nullish_refinements = inside;
                let reachable =
                    expression_boolean_literal(&while_statement.condition) != Some(false);
                self.with_reachable_effects(reachable, |resolver| {
                    resolver.resolve_loop_body(&while_statement.body)
                });
                self.join_nullish_refinements(outside);
            }
            StatementKind::DoWhile(do_while_statement) => {
                self.resolve_loop_body(&do_while_statement.body);
                self.resolve_expression(&do_while_statement.condition);
            }
            StatementKind::For(for_statement) => {
                self.push_scope();
                if let Some(initializer) = &for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => {
                            self.resolve_variable(variable, false)
                        }
                        ForInitializer::Expression(expression) => {
                            self.resolve_expression(expression);
                        }
                    }
                }
                if let Some(condition) = &for_statement.condition {
                    self.resolve_expression(condition);
                }
                if let Some(update) = &for_statement.update {
                    self.resolve_expression(update);
                }
                self.resolve_loop_body(&for_statement.body);
                self.pop_scope();
            }
            StatementKind::ForIn(for_in_statement) => {
                self.resolve_expression(&for_in_statement.expression);
                self.push_scope();
                let key_type = Some(self.intern_type(StaticType::String));
                self.resolve_for_each_binding(&for_in_statement.binding, key_type);
                self.resolve_loop_body(&for_in_statement.body);
                self.pop_scope();
            }
            StatementKind::ForOf(for_of_statement) => {
                if for_of_statement.is_await && !self.context().await_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        for_of_statement.span,
                        "`for await` is only allowed at module top level or inside an async function",
                    ));
                }
                self.resolve_expression(&for_of_statement.expression);
                let source_type = self.static_type_for_expression(&for_of_statement.expression);
                let element_type = source_type.and_then(|source_type| {
                    match self.for_of_element_type(source_type, for_of_statement.is_await) {
                        Ok((element_type, error_type)) => {
                            if for_of_statement.is_await {
                                if let Some(error_type) = error_type {
                                    self.flow_rejections.insert(RejectionSite::Iteration(for_of_statement), error_type);
                                    let value = self.intern_type(StaticType::Void);
                                    let promise = self.intern_type(StaticType::Promise {
                                        value,
                                        error: error_type,
                                    });
                                    self.record_promise_errors(promise, true);
                                }
                            }
                            Some(element_type)
                        }
                        Err(ForOfFailure::Asynchronous) => {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                for_of_statement.expression.span,
                                "for-of-not-iterable",
                                "for...of requires a synchronously iterable value; asynchronous iteration requires `for await...of`",
                            ));
                            None
                        }
                        Err(ForOfFailure::NotIterable) => {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                for_of_statement.expression.span,
                                "for-of-not-iterable",
                                "for...of requires a value implementing Iterable or Iterator via the structured iterator()/next() protocol",
                            ));
                            None
                        }
                    }
                });
                self.push_scope();
                self.resolve_for_each_binding(&for_of_statement.binding, element_type);
                self.resolve_loop_body(&for_of_statement.body);
                self.pop_scope();
            }
            StatementKind::Break(break_statement) => {
                if self.context().break_allowed {
                    self.record_loop_exit_refinements();
                }
                if !self.context().break_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        break_statement.span,
                        "`break` is only allowed inside a loop",
                    ));
                }
            }
            StatementKind::Continue(continue_statement) => {
                if self.context().continue_allowed {
                    self.record_loop_exit_refinements();
                }
                if !self.context().continue_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        continue_statement.span,
                        "`continue` is only allowed inside a loop",
                    ));
                }
            }
            StatementKind::Try(try_statement) => self.resolve_try(try_statement),
            StatementKind::Using(using_statement) => {
                if using_statement.is_await && !self.context().await_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        using_statement.span,
                        "`await using` is only allowed at module top level or inside an async function",
                    ));
                }
                for declaration in &using_statement.declarations {
                    if !self.current_scope_contains(&declaration.name.name) {
                        self.declare(&declaration.name, BindingKind::Const, false);
                    }
                    if let Some(type_node) = &declaration.type_node {
                        self.resolve_type_node(type_node);
                        let type_id = self.static_type_for_annotation(type_node);
                        self.set_binding_type(&declaration.name.name, type_id);
                    }
                }
                for declaration in &using_statement.declarations {
                    self.resolve_expression(&declaration.initializer);
                    if declaration.type_node.is_none() {
                        let inferred = self.static_type_for_expression(&declaration.initializer);
                        self.set_binding_type(&declaration.name.name, inferred);
                    }
                    self.initialize_binding_if_kind(&declaration.name, BindingKind::Const);
                    self.check_using_resource(declaration, using_statement.is_await);
                    if using_statement.is_await {
                        if let Some(error) = self.using_release_error_type(declaration) {
                            let error = self.record_await_using_release_error(error);
                            self.flow_rejections
                                .insert(RejectionSite::Release(declaration), error);
                        }
                    }
                }
                if is_module_scope {
                    for declaration in &using_statement.declarations {
                        let type_id = self
                            .lookup(&declaration.name.name)
                            .and_then(|binding| binding.type_id);
                        let qualified = self.current_qualified_name(&declaration.name.name);
                        self.capture_linked_value_type(&qualified, type_id);
                    }
                }
            }
            StatementKind::Block(block) => self.resolve_block_with_refinements(block, true),
            StatementKind::Expression(expression_statement) => {
                self.resolve_expression(&expression_statement.expression);
            }
            StatementKind::Empty => {}
        }
    }
}
