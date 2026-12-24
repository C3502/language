//! Resolver lifecycle, scopes, and prelude setup.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn new(
        unavailable_functions: HashSet<String>,
        target: CompilationTarget,
    ) -> Self {
        Self {
            module_strings: None,
            nullish_refinements: HashMap::new(),
            immediate_closure_writes: Vec::new(),
            loop_exit_refinements: Vec::new(),
            diagnostics: Vec::new(),
            scopes: Vec::new(),
            quote_lookups: HashMap::new(),
            registered_quote_modules: HashSet::new(),
            import_type_query_names: HashMap::new(),
            module_namespace_types: HashMap::new(),
            module_namespace_type_ids: HashMap::new(),
            module_initialization_error_type_ids: HashMap::new(),
            in_macro_declaration: false,
            contexts: vec![Context {
                returns_allowed: false,
                return_value_required: false,
                return_type: None,
                return_promise_type: None,
                generator_yield: None,
                await_allowed: true,
                this_allowed: false,
                super_allowed: false,
                break_allowed: false,
                continue_allowed: false,
                catch_depth: 0,
            }],
            inferred_generator_yields: Vec::new(),
            class_contexts: Vec::new(),
            classes: HashMap::new(),
            class_definitions: HashSet::new(),
            enums: HashMap::new(),
            interfaces: HashMap::new(),
            registered_interface_declarations: HashSet::new(),
            heritage_instances: None,
            annotation_semantics: AnnotationSemantics::default(),
            qualified_types: HashMap::new(),
            qualified_type_aliases: HashMap::new(),
            namespace_declarations: HashMap::new(),
            namespace_type_alias_blocks: HashMap::new(),
            namespace_private_paths: HashMap::new(),
            namespace_members: HashMap::new(),
            std_namespaces: HashMap::new(),
            linked_imports: None,
            global_extensions: Vec::new(),
            current_module: None,
            injected_global_interface_spans: HashSet::new(),
            registered_linked_modules: HashSet::new(),
            standard_type_identities: HashSet::new(),
            standard_collection_types_installed: false,
            type_only_import_names: HashSet::new(),
            type_only_namespaces: HashSet::new(),
            readonly_namespace_roots: HashSet::new(),
            types: Vec::new(),
            type_ids_by_key: HashMap::new(),
            object_types: Vec::new(),
            next_type_parameter_id: 0,
            type_parameter_constraints: HashMap::new(),
            runtime_type_parameters: HashMap::new(),
            runtime_type_imports: HashMap::new(),
            runtime_descriptors: DescriptorAnalysis::default(),
            expression_static_types: HashMap::new(),
            chain_static_types: HashMap::new(),
            chain_static_types_in_progress: HashSet::new(),
            chain_static_type_depth: 0,
            editor_types: None,
            flow_expression_types: HashMap::new(),
            flow_rejections: HashMap::new(),
            flow_catch_handlers: HashMap::new(),
            expression_expected_types: HashMap::new(),
            inferred_types: Vec::new(),
            local_type_aliases: Vec::new(),
            type_computation_cache: HashMap::new(),
            type_computation_depth: 0,
            reported_match_value_errors: HashSet::new(),
            reported_match_result_errors: HashSet::new(),
            reported_operator_errors: HashSet::new(),
            reported_indexed_access_errors: HashSet::new(),
            reported_expression_errors: HashSet::new(),
            reported_call_errors: HashSet::new(),
            reported_type_query_member_errors: HashSet::new(),
            reported_type_match_instances: HashSet::new(),
            enum_constructor_callees: HashSet::new(),
            match_value_cache: HashMap::new(),
            arrow_return_overrides: HashMap::new(),
            promise_effects: Vec::new(),
            module_initialization_error: None,
            catch_scopes: Vec::new(),
            next_scope_id: 1,
            unavailable_functions,
            target,
            ambient_spans: HashSet::new(),
            declaration_file: false,
            standard_library: false,
        }
    }

    pub(in crate::resolve) fn resolve_source_file(&mut self, source_file: &SourceFile) {
        self.declaration_file = source_file.is_declaration_file();
        self.standard_library = source_file.is_standard_library();
        self.ambient_spans = source_file
            .ambient_spans
            .iter()
            .map(|span| (span.start, span.end))
            .collect();
        self.annotation_semantics =
            AnnotationSemantics::from_source(source_file, self.linked_imports.as_ref());
        let tracks_module_initialization = self.linked_imports.is_some();
        if tracks_module_initialization {
            self.begin_promise_effects(None, Span::empty(0), true);
        }
        self.push_scope();
        self.install_prelude(!source_file.is_standard_library());
        self.install_global_extensions(source_file);
        self.push_scope();

        let lowered = self.lower_quote_references(source_file);
        let source_file = lowered.as_ref().unwrap_or(source_file);
        self.predeclare_scope_bindings(&source_file.statements);
        self.resolve_statement_list(&source_file.statements, true);
        self.resolve_export_lists(&source_file.statements);

        self.pop_scope();
        self.pop_scope();
        if tracks_module_initialization {
            self.module_initialization_error = self.finish_promise_effects();
        }
        for diagnostic in &mut self.diagnostics {
            if diagnostic.message.contains('\0') {
                for (key, lookup) in &self.quote_lookups {
                    diagnostic.message = diagnostic.message.replace(key, &lookup.spelling);
                }
            }
        }
    }

    pub(in crate::resolve) fn lower_quote_references(
        &mut self,
        source_file: &SourceFile,
    ) -> Option<SourceFile> {
        if source_file.quote_modules.is_empty() {
            return None;
        }
        let mut source_file = source_file.clone();
        let mut keys = BTreeMap::new();
        crate::macros::visit_quote_references(&mut source_file, &mut |identifier| {
            let Some(origin) = identifier.quote_origin.take() else {
                return;
            };
            if origin.module != QuoteModule::Local {
                identifier.span = origin.invocation;
            }
            let identity = (origin.module.clone(), identifier.name.clone());
            let next = keys.len();
            let key = keys.entry(identity).or_insert_with(|| {
                let key = format!("\0quote{next}\0");
                self.quote_lookups.insert(
                    key.clone(),
                    QuoteLookup {
                        spelling: identifier.name.clone(),
                        module: origin.module.clone(),
                        span: identifier.span,
                    },
                );
                key
            });
            identifier.name.clone_from(key);
        });
        if keys.is_empty() {
            return None;
        }
        let Some(environment) = self.linked_imports.clone() else {
            return Some(source_file);
        };
        for ((module, name), key) in keys {
            let QuoteModule::Linked(path) = module else {
                continue;
            };
            let Some(binding) = environment.project.quote_scope_binding(&path, &name) else {
                continue;
            };
            let alias = Identifier::new(self.quote_lookups[&key].span, key);
            self.predeclare_quote_binding(alias, binding);
        }
        Some(source_file)
    }

    pub(in crate::resolve) fn predeclare_quote_binding(
        &mut self,
        alias: Identifier,
        binding: LinkedQuoteBinding,
    ) {
        match binding {
            LinkedQuoteBinding::Named { import, local } => {
                self.register_quote_module_types(&import.module);
                let mutable = local
                    && matches!(
                        import.export.value,
                        Some(LinkedValue::Variable {
                            kind: VariableKind::Let,
                            ..
                        })
                    );
                self.predeclare_linked_named_import(&alias, *import);
                if mutable {
                    if let Some(binding) = self
                        .scopes
                        .last_mut()
                        .and_then(|scope| scope.values.get_mut(&alias.name))
                    {
                        binding.kind = BindingKind::Let;
                    }
                }
            }
            LinkedQuoteBinding::Namespace(import) => {
                self.predeclare_linked_namespace_import(
                    &alias,
                    &import.module,
                    &LinkedNamespace {
                        members: import.module.exports.clone(),
                    },
                    import.type_only,
                );
            }
            LinkedQuoteBinding::Standard {
                specifier,
                member,
                type_only,
            } => {
                let span = alias.span;
                let mut import = ImportDeclaration {
                    span,
                    annotations: Vec::new(),
                    is_type_only: type_only,
                    default_import: None,
                    namespace_import: None,
                    named_imports: Vec::new(),
                    source: StringLiteral {
                        span,
                        value: specifier,
                    },
                };
                if let Some(member) = member {
                    import.named_imports.push(ImportSpecifier {
                        span,
                        is_type_only: false,
                        imported: ModuleExportName::Identifier(Identifier::new(span, member)),
                        local: Some(alias),
                    });
                } else {
                    import.namespace_import = Some(alias);
                }
                self.predeclare_import(&import);
            }
        }
    }

    pub(in crate::resolve) fn register_quote_module_types(&mut self, module: &LinkedModule) {
        if self.registered_quote_modules.insert(module.path.clone()) {
            for export in module.locals.values() {
                self.register_linked_export_types(export, module);
            }
        }
    }

    pub(in crate::resolve) fn quote_lookup_scope<'scope, 'name>(
        &'scope self,
        name: &'name str,
    ) -> (&'name str, &'scope [Scope])
    where
        'scope: 'name,
    {
        match self.quote_lookups.get(name) {
            Some(QuoteLookup {
                module: QuoteModule::Local,
                spelling,
                ..
            }) => (spelling, &self.scopes[..self.scopes.len().min(2)]),
            Some(QuoteLookup {
                module: QuoteModule::Prelude,
                spelling,
                ..
            }) => (spelling, &self.scopes[..self.scopes.len().min(1)]),
            _ => (name, &self.scopes),
        }
    }

    pub(in crate::resolve) fn push_scope(&mut self) {
        self.push_scope_with_boundary(false);
    }

    pub(in crate::resolve) fn push_function_scope(&mut self) {
        self.push_scope_with_boundary(true);
    }

    pub(in crate::resolve) fn push_scope_with_boundary(&mut self, is_function_boundary: bool) {
        let id = self.next_scope_id;
        self.next_scope_id += 1;
        let parent_refinements = if is_function_boundary {
            std::mem::take(&mut self.nullish_refinements)
        } else {
            self.nullish_refinements.clone()
        };
        self.scopes.push(Scope {
            receiver: self.lexical_receiver(),
            id,
            is_function_boundary,
            parent_refinements,
            values: HashMap::new(),
            types: HashMap::new(),
            namespace_roots: HashMap::new(),
            namespace_block: None,
            type_only_imports: HashSet::new(),
            unresolved_value_types: HashMap::new(),
            type_aliases: HashMap::new(),
            generic_type_parameters: HashMap::new(),
            type_parameters: HashSet::new(),
            runtime_type_parameters: HashMap::new(),
            function_overloads: HashMap::new(),
            function_contracts: HashMap::new(),
        });
    }

    pub(in crate::resolve) fn lexical_receiver(&self) -> Option<usize> {
        self.scopes.last().and_then(|scope| scope.receiver)
    }

    pub(in crate::resolve) fn pop_scope(&mut self) {
        let scope = self.scopes.pop().expect("scope exists");
        let mut parent = scope.parent_refinements;
        if !scope.is_function_boundary {
            parent.retain(|key, original| self.nullish_refinements.get(key) == Some(original));
        }
        self.nullish_refinements = parent;
    }

    pub(in crate::resolve) fn install_prelude(&mut self, include_core_std: bool) {
        for &name in stdlib::LANGUAGE_TYPES {
            let scope = self.scopes.last_mut().expect("scope exists");
            scope.types.insert(
                name.to_owned(),
                TypeBinding {
                    span: Span::empty(0),
                    kind: TypeBindingKind::TypeAlias,
                    arity: Some(TypeArity {
                        required: 0,
                        total: 0,
                    }),
                    canonical: Some(name.to_owned()),
                },
            );
        }

        if let Some(operators) = crate::project::standard_declaration_module("std/operator") {
            self.register_linked_module_types(&operators);
        }
        if !include_core_std {
            return;
        }
        let Some(module) = crate::project::standard_declaration_module("std") else {
            return;
        };
        self.register_linked_module_types(&module);
        for &name in stdlib::PRELUDE_VALUES {
            let Some(export) = module.exports.get(name).cloned() else {
                continue;
            };
            let constructible =
                stdlib::export("std", name).is_some_and(|export| export.constructible);
            self.predeclare_linked_named_import(
                &Identifier::new(Span::empty(0), name),
                LinkedImport {
                    module: module.clone(),
                    export,
                    type_only: false,
                },
            );
            if constructible {
                self.mark_binding_constructible(name);
            }
        }
    }

    pub(in crate::resolve) fn install_global_extensions(&mut self, source_file: &SourceFile) {
        if self.current_module.is_none() {
            for interface in global_interface_declarations(source_file) {
                self.injected_global_interface_spans.insert(interface.span);
                self.install_global_interface(interface.clone());
            }
            return;
        }
        for extension in self.global_extensions.clone() {
            if self.current_module.as_deref() == Some(extension.module.as_path()) {
                self.injected_global_interface_spans.insert(extension.span);
            }
            self.install_global_interface(extension.interface);
        }
    }

    pub(in crate::resolve) fn install_global_interface(
        &mut self,
        mut interface: InterfaceDeclaration,
    ) {
        let name = self.declaration_canonical_name(&interface.name.name);
        let prelude_class = self
            .canonical_type_name(&name)
            .filter(|identity| std_prelude_class_name(identity).is_some())
            .map(str::to_owned);
        let canonical = prelude_class.clone().unwrap_or(name);
        interface.name.name = canonical.clone();
        if self.lookup_type_binding(&canonical).is_none() {
            let arity = Some(type_parameter_arity(&interface.type_parameters));
            if self.declare_type_name(&interface.name, TypeBindingKind::Interface, arity) {
                self.set_type_binding_canonical(&canonical, Some(canonical.clone()));
                self.record_generic_type_parameters(&canonical, &interface.type_parameters);
            }
        }
        self.register_interface(&interface);
        if let Some(class_name) = prelude_class {
            let extension_type = TypeNode {
                span: interface.name.span,
                kind: TypeNodeKind::Named {
                    name: interface.name,
                    arguments: Vec::new(),
                },
            };
            self.install_interface_default_methods(
                &class_name,
                &extension_type,
                &mut HashSet::new(),
            );
        }
    }

    pub(in crate::resolve) fn is_injected_global_interface(&self, statement: &Statement) -> bool {
        matches!(
            &statement.kind,
            StatementKind::Interface(interface)
                if self
                    .injected_global_interface_spans
                    .contains(&interface.span)
        )
    }

    pub(in crate::resolve) fn predeclare_scope_bindings(&mut self, statements: &[Statement]) {
        let scope = self.scopes.last().expect("scope exists");
        if scope.namespace_block.is_none() {
            let local_scope = (self.scopes.len() > 2).then_some(scope.id);
            self.collect_namespace_bindings(statements, None, local_scope);
        }
        for statement in statements {
            self.predeclare_statement_binding(statement);
        }
        // Hoisted signatures also see declarations later in the same block. Infer
        // initializer types in a temporary scope to keep the real TDZ bindings intact.
        let declarations = statements.iter().map(|statement| match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    inner.as_ref()
                }
                _ => statement,
            },
            _ => statement,
        });
        let functions: Vec<_> = declarations
            .clone()
            .filter_map(|statement| match &statement.kind {
                StatementKind::Function(function)
                    if function.parameters.iter().any(parameter_infers_default) =>
                {
                    Some(function)
                }
                _ => None,
            })
            .collect();
        if functions.is_empty() {
            return;
        }
        self.push_scope();
        for statement in declarations {
            let StatementKind::Variable(variable) = &statement.kind else {
                continue;
            };
            for declaration in &variable.declarations {
                let Some(name) = declaration.pattern.as_identifier() else {
                    continue;
                };
                let inferred = declaration
                    .type_node
                    .as_ref()
                    .and_then(|node| self.static_type_for_annotation(node))
                    .or_else(|| {
                        declaration
                            .initializer
                            .as_ref()
                            .and_then(|value| self.static_type_for_expression(value))
                    });
                self.declare(name, BindingKind::Const, true);
                self.set_binding_type(&name.name, inferred);
            }
        }
        let inferred: Vec<_> = functions
            .into_iter()
            .map(|function| (function, self.parameter_contracts(&function.parameters)))
            .collect();
        self.pop_scope();
        for (function, parameters) in inferred {
            self.update_function_parameters(function, &parameters);
        }
    }
}
