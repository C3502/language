//! Namespace declaration and re-export resolution.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn collect_namespace_bindings(
        &mut self,
        statements: &[Statement],
        block: Option<&NamespaceBlock>,
        local_scope: Option<usize>,
    ) {
        for statement in statements {
            let (inner, exported) = match &statement.kind {
                StatementKind::Export(export) => match &export.kind {
                    ExportKind::Declaration(inner) => (inner.as_ref(), true),
                    ExportKind::DefaultDeclaration(inner) => (inner.as_ref(), false),
                    _ => continue,
                },
                _ => (statement, false),
            };
            let parent = block.map(|block| {
                if exported {
                    block.path.as_str()
                } else {
                    block.private_path.as_str()
                }
            });

            match &inner.kind {
                StatementKind::Namespace(namespace) => {
                    self.collect_namespace_declaration(namespace, block, exported, local_scope);
                }
                _ => {
                    if let (Some(parent), Some(block)) = (parent, block) {
                        self.collect_namespace_member(inner, parent, block);
                    }
                }
            }
        }
        if let Some(block) = block {
            self.collect_namespace_export_lists(statements, block);
        }
    }

    pub(in crate::resolve) fn collect_namespace_declaration(
        &mut self,
        namespace: &NamespaceDeclaration,
        parent: Option<&NamespaceBlock>,
        exported: bool,
        local_scope: Option<usize>,
    ) {
        let Some((first, rest)) = namespace.name.segments.split_first() else {
            return;
        };
        let root = match parent {
            Some(parent) => {
                let container = if exported {
                    &parent.path
                } else {
                    &parent.private_path
                };
                self.collect_namespace_segment(container, first)
            }
            None => match local_scope {
                Some(scope_id) => format!("{}#scope{scope_id}", first.name),
                None => first.name.clone(),
            },
        };
        self.namespace_private_paths
            .entry(root.clone())
            .or_default();
        let mut path = root.clone();
        for segment in rest {
            path = self.collect_namespace_segment(&path, segment);
        }
        let private_path = format!(
            "{path}#block{}:{}",
            namespace.span.start, namespace.span.end
        );
        self.namespace_private_paths
            .entry(path.clone())
            .or_default()
            .push(private_path.clone());
        let enclosing_scope_id = parent.map_or_else(
            || self.scopes.last().expect("scope exists").id,
            |parent| parent.enclosing_scope_id,
        );
        let block = NamespaceBlock {
            path,
            private_path,
            enclosing_scope_id,
            parent: parent.map(|parent| Rc::new(parent.clone())),
        };
        self.namespace_declarations.insert(
            namespace.span,
            NamespaceDeclarationBinding {
                root,
                block: block.clone(),
            },
        );
        self.collect_namespace_bindings(&namespace.body, Some(&block), None);
    }

    pub(in crate::resolve) fn collect_namespace_segment(
        &mut self,
        parent: &str,
        segment: &Identifier,
    ) -> String {
        self.insert_namespace_member(
            parent,
            segment.name.clone(),
            QualifiedValue {
                kind: BindingKind::Namespace,
                namespace: true,
                constructible: false,
                span: segment.span,
                declaration: None,
                type_id: None,
            },
        );
        let path = join_namespace_path(parent, &segment.name);
        self.insert_qualified_type_binding(&path, segment.span, TypeBindingKind::Namespace, None);
        self.namespace_private_paths
            .entry(path.clone())
            .or_default();
        path
    }

    pub(in crate::resolve) fn collect_namespace_member(
        &mut self,
        statement: &Statement,
        parent: &str,
        block: &NamespaceBlock,
    ) {
        match &statement.kind {
            StatementKind::Annotation(annotation) => {
                let canonical = join_namespace_path(parent, &annotation.name.name);
                self.register_annotation_properties(&canonical, annotation, None);
                self.insert_qualified_type_binding(
                    &canonical,
                    annotation.name.span,
                    TypeBindingKind::Annotation,
                    Some(TypeArity {
                        required: 0,
                        total: 0,
                    }),
                );
                self.collect_namespace_value(
                    parent,
                    &annotation.name,
                    BindingKind::Annotation,
                    false,
                    None,
                );
            }
            StatementKind::Macro(declaration) => self.collect_namespace_value(
                parent,
                &declaration.name,
                BindingKind::Macro,
                false,
                None,
            ),
            StatementKind::Class(class) => {
                let canonical = join_namespace_path(parent, &class.name.name);
                self.register_class(
                    &canonical,
                    self.descriptor_callable(&canonical, class.span),
                    class.is_abstract,
                    class.extends.as_ref(),
                    &class.type_parameters,
                    &class.implements,
                    &class.members,
                );
                self.insert_qualified_type_binding(
                    &canonical,
                    class.name.span,
                    TypeBindingKind::Class,
                    Some(type_parameter_arity(&class.type_parameters)),
                );
                self.collect_namespace_value(
                    parent,
                    &class.name,
                    BindingKind::Class,
                    true,
                    Some(NamespaceValueDeclaration::Class {
                        canonical: canonical.clone(),
                    }),
                );
            }
            StatementKind::Function(function) => {
                let mut contract = self.callable_contract(
                    function.span,
                    MemberAccess::Public,
                    &function.type_parameters,
                    &function.parameters,
                    function.return_type.as_ref(),
                    false,
                    function.is_async && !function.is_generator,
                    false,
                );
                contract.namespace_block = Some(block.clone());
                if !function.type_parameters.is_empty() {
                    let qualified = join_namespace_path(parent, &function.name.name);
                    contract.descriptor_owner =
                        Some(self.descriptor_callable(&qualified, function.span));
                }
                self.collect_namespace_value(
                    parent,
                    &function.name,
                    BindingKind::Function,
                    false,
                    Some(NamespaceValueDeclaration::Function(vec![contract])),
                );
            }
            StatementKind::Enum(enum_declaration) => {
                let canonical = join_namespace_path(parent, &enum_declaration.name.name);
                let mut registered = enum_declaration.clone();
                registered.name.name = canonical.clone();
                let category = self.enum_category(enum_declaration, None);
                self.register_enum(&registered, category);
                self.enums
                    .get_mut(&canonical)
                    .expect("registered enum")
                    .namespace_block = Some(block.clone());
                self.insert_qualified_type_binding(
                    &canonical,
                    enum_declaration.name.span,
                    TypeBindingKind::Enum,
                    Some(type_parameter_arity(&enum_declaration.type_parameters)),
                );
                if category.has_value() {
                    self.collect_namespace_value(
                        parent,
                        &enum_declaration.name,
                        BindingKind::Enum,
                        false,
                        Some(NamespaceValueDeclaration::Enum { canonical }),
                    );
                }
            }
            StatementKind::Interface(interface) => {
                let canonical = join_namespace_path(parent, &interface.name.name);
                let mut registered = interface.clone();
                registered.name.name = canonical.clone();
                self.register_interface(&registered);
                self.insert_qualified_type_binding(
                    &canonical,
                    interface.name.span,
                    TypeBindingKind::Interface,
                    Some(type_parameter_arity(&interface.type_parameters)),
                );
            }
            StatementKind::TypeAlias(type_alias) => {
                let canonical = join_namespace_path(parent, &type_alias.name.name);
                if self.insert_qualified_type_binding(
                    &canonical,
                    type_alias.name.span,
                    TypeBindingKind::TypeAlias,
                    Some(type_parameter_arity(&type_alias.type_parameters)),
                ) {
                    let mut type_alias = type_alias.clone();
                    type_alias.name.name = canonical.clone();
                    self.qualified_type_aliases
                        .insert(canonical.clone(), type_alias);
                    self.namespace_type_alias_blocks
                        .insert(canonical, block.clone());
                }
            }
            StatementKind::Variable(variable) => {
                let kind = match variable.kind {
                    VariableKind::Let => BindingKind::Let,
                    VariableKind::Const => BindingKind::Const,
                };
                for declaration in &variable.declarations {
                    for identifier in binding_pattern_identifiers(&declaration.pattern) {
                        self.collect_namespace_value(
                            parent,
                            identifier,
                            kind,
                            false,
                            Some(NamespaceValueDeclaration::Variable {
                                type_node: declaration.type_node.clone(),
                                initializer: declaration.initializer.clone(),
                            }),
                        );
                    }
                }
            }
            StatementKind::Using(using_statement) => {
                for declaration in &using_statement.declarations {
                    self.collect_namespace_value(
                        parent,
                        &declaration.name,
                        BindingKind::Const,
                        false,
                        Some(NamespaceValueDeclaration::Variable {
                            type_node: declaration.type_node.clone(),
                            initializer: Some(declaration.initializer.clone()),
                        }),
                    );
                }
            }
            _ => {}
        }
    }

    pub(in crate::resolve) fn collect_namespace_export_lists(
        &mut self,
        statements: &[Statement],
        block: &NamespaceBlock,
    ) {
        let mut star_reexports = Vec::new();
        for statement in statements {
            let StatementKind::Export(export) = &statement.kind else {
                continue;
            };
            match &export.kind {
                ExportKind::Named {
                    is_type_only,
                    specifiers,
                    source: None,
                } => {
                    for specifier in specifiers {
                        let Some(local) = specifier.local.as_identifier() else {
                            continue;
                        };
                        let exported = specifier
                            .exported
                            .as_ref()
                            .map_or(local.name.as_str(), module_export_name);
                        let span = specifier
                            .exported
                            .as_ref()
                            .map_or(local.span, ModuleExportName::span);

                        if !is_type_only && !specifier.is_type_only {
                            let value = self
                                .namespace_member_at(&block.private_path, &local.name)
                                .or_else(|| self.namespace_member_at(&block.path, &local.name));
                            if let Some((namespace, name, member)) = value {
                                if namespace != block.path || name != exported {
                                    let mut member = member.clone();
                                    member.span = span;
                                    member.declaration = Some(NamespaceValueDeclaration::Export {
                                        namespace: namespace.to_owned(),
                                        name: name.to_owned(),
                                    });
                                    self.insert_namespace_member(
                                        &block.path,
                                        exported.to_owned(),
                                        member,
                                    );
                                }
                            }
                        }

                        let path = join_namespace_path(&block.path, exported);
                        let binding = self
                            .qualified_types
                            .get(&join_namespace_path(&block.private_path, &local.name))
                            .or_else(|| {
                                self.qualified_types
                                    .get(&join_namespace_path(&block.path, &local.name))
                            })
                            .cloned();
                        if let Some(binding) = binding {
                            let already_exported = self
                                .qualified_types
                                .get(&path)
                                .is_some_and(|existing| existing.canonical == binding.canonical);
                            if !already_exported
                                && self.insert_qualified_type_binding(
                                    &path,
                                    span,
                                    binding.kind,
                                    binding.arity,
                                )
                            {
                                self.qualified_types
                                    .get_mut(&path)
                                    .expect("qualified type binding exists")
                                    .canonical = binding.canonical;
                            }
                        }
                    }
                }
                ExportKind::Named {
                    is_type_only,
                    specifiers,
                    source: Some(source),
                } => {
                    for specifier in specifiers {
                        let imported = module_export_name(&specifier.local);
                        let exported = specifier
                            .exported
                            .as_ref()
                            .map_or(imported, module_export_name);
                        let span = specifier
                            .exported
                            .as_ref()
                            .map_or(specifier.local.span(), ModuleExportName::span);
                        self.collect_namespace_source_reexport(
                            block,
                            source,
                            imported,
                            exported.to_owned(),
                            *is_type_only || specifier.is_type_only,
                            span,
                        );
                    }
                }
                ExportKind::All {
                    is_type_only,
                    namespace: Some(namespace),
                    source,
                } => {
                    let exported = module_export_name(namespace);
                    self.collect_namespace_namespace_reexport(
                        block,
                        source,
                        exported.to_owned(),
                        *is_type_only,
                        namespace.span(),
                    );
                }
                ExportKind::All {
                    is_type_only,
                    namespace: None,
                    source,
                } => {
                    star_reexports.push((source.clone(), *is_type_only));
                }
                _ => {}
            }
        }
        if !star_reexports.is_empty() {
            self.collect_namespace_star_reexports(block, &star_reexports);
        }
    }

    pub(in crate::resolve) fn collect_namespace_source_reexport(
        &mut self,
        block: &NamespaceBlock,
        source: &StringLiteral,
        imported: &str,
        exported: String,
        type_only: bool,
        span: Span,
    ) {
        let Some((module, mut export)) = self.namespace_reexport_export(source, imported, span)
        else {
            return;
        };
        if type_only {
            if export.ty.is_none() {
                self.report_namespace_reexport_kind(source, imported, true, span);
                return;
            }
            retain_linked_export_types(&mut export);
        } else if export.value.is_none() {
            self.report_namespace_reexport_kind(source, imported, false, span);
            return;
        }
        self.materialize_linked_namespace(
            &block.path,
            &LinkedNamespace {
                members: BTreeMap::from([(exported, export)]),
            },
            &module,
            !type_only,
        );
    }

    pub(in crate::resolve) fn collect_namespace_namespace_reexport(
        &mut self,
        block: &NamespaceBlock,
        source: &StringLiteral,
        exported: String,
        type_only: bool,
        _span: Span,
    ) {
        let Some((module, members)) = self.namespace_reexport_exports(source) else {
            return;
        };
        let members = if type_only {
            let mut namespace = LinkedNamespace { members };
            retain_linked_namespace_types(&mut namespace);
            namespace.members
        } else {
            members
        };
        if members.is_empty() {
            return;
        }
        let export = LinkedExport {
            value: (!type_only).then_some(LinkedValue::Namespace),
            ty: Some(LinkedType::Namespace(LinkedNamespace {
                members: members.clone(),
            })),
            namespace: Some(LinkedNamespace { members }),
            origin: Some(linked_origin(&module.path, "<namespace>")),
        };
        self.materialize_linked_namespace(
            &block.path,
            &LinkedNamespace {
                members: BTreeMap::from([(exported, export)]),
            },
            &module,
            !type_only,
        );
    }

    pub(in crate::resolve) fn collect_namespace_star_reexports(
        &mut self,
        block: &NamespaceBlock,
        sources: &[(StringLiteral, bool)],
    ) {
        type Contribution = (String, Rc<LinkedModule>, LinkedExport, Span);
        let mut contributions: BTreeMap<String, Vec<Contribution>> = BTreeMap::new();
        for (source, type_only) in sources {
            let Some((module, exports)) = self.namespace_reexport_exports(source) else {
                continue;
            };
            for (name, mut export) in exports {
                if name == "default" || self.namespace_has_explicit_member(block, &name) {
                    continue;
                }
                if *type_only {
                    if export.ty.is_none() {
                        continue;
                    }
                    retain_linked_export_types(&mut export);
                }
                if export.value.is_none() && export.ty.is_none() {
                    continue;
                }
                let origin = export
                    .origin
                    .clone()
                    .unwrap_or_else(|| format!("{}::{name}", module.path.display()));
                let module = self.namespace_reexport_definition_module(module.clone(), &export);
                contributions
                    .entry(name)
                    .or_default()
                    .push((origin, module, export, source.span));
            }
        }

        for (name, candidates) in contributions {
            let mut by_origin: BTreeMap<String, (Rc<LinkedModule>, LinkedExport, Span)> =
                BTreeMap::new();
            for (origin, module, export, span) in candidates {
                by_origin
                    .entry(origin)
                    .and_modify(|(existing_module, existing, existing_span)| {
                        if existing.value.is_none() {
                            existing.value = export.value.clone();
                        }
                        if existing.ty.is_none() {
                            existing.ty = export.ty.clone();
                        }
                        if existing.namespace.is_none() {
                            existing.namespace = export.namespace.clone();
                        }
                        if existing_module.path != module.path {
                            *existing_module = module.clone();
                        }
                        *existing_span = span;
                    })
                    .or_insert((module, export, span));
            }
            if by_origin.len() != 1 {
                let origins = by_origin.keys().cloned().collect::<Vec<_>>().join(", ");
                let span = by_origin
                    .values()
                    .next()
                    .map_or_else(|| Span::empty(0), |(_, _, span)| *span);
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "ambiguous-export",
                    format!(
                        "namespace `{}` has conflicting star re-exports for `{name}`: {origins}",
                        display_namespace_path(&block.path)
                    ),
                ));
                continue;
            }
            let Some((_, (module, export, _))) = by_origin.into_iter().next() else {
                continue;
            };
            self.materialize_linked_namespace(
                &block.path,
                &LinkedNamespace {
                    members: BTreeMap::from([(name, export)]),
                },
                &module,
                true,
            );
        }
    }

    pub(in crate::resolve) fn namespace_has_explicit_member(
        &self,
        block: &NamespaceBlock,
        name: &str,
    ) -> bool {
        self.namespace_members
            .get(&block.path)
            .is_some_and(|members| members.contains_key(name))
            || self
                .qualified_types
                .contains_key(&join_namespace_path(&block.path, name))
    }

    pub(in crate::resolve) fn namespace_reexport_export(
        &mut self,
        source: &StringLiteral,
        imported: &str,
        span: Span,
    ) -> Option<(Rc<LinkedModule>, LinkedExport)> {
        if stdlib::is_std_specifier(&source.value) {
            let module = crate::project::standard_declaration_module(&source.value)?;
            let Some(export) = stdlib::export(&source.value, imported) else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "unknown-std-export",
                    format!(
                        "standard module `{}` does not export `{imported}`",
                        source.value
                    ),
                ));
                return None;
            };
            let export = linked_std_declaration_export(&module, &export)?;
            let module = self.namespace_reexport_definition_module(module, &export);
            return Some((module, export));
        }
        let module = self
            .linked_imports
            .as_ref()?
            .resolve_module(&source.value)?;
        let export = module.exports.get(imported)?.clone();
        let module = self.namespace_reexport_definition_module(module, &export);
        Some((module, export))
    }

    pub(in crate::resolve) fn namespace_reexport_exports(
        &mut self,
        source: &StringLiteral,
    ) -> Option<(Rc<LinkedModule>, BTreeMap<String, LinkedExport>)> {
        if stdlib::is_std_specifier(&source.value) {
            let module = crate::project::standard_declaration_module(&source.value)?;
            let exports = self.resolve_std_reexport_source(source)?;
            let exports = exports
                .iter()
                .filter_map(|export| {
                    linked_std_declaration_export(&module, export)
                        .map(|linked| (export.name.to_owned(), linked))
                })
                .collect();
            return Some((module, exports));
        }
        let module = self
            .linked_imports
            .as_ref()?
            .resolve_module(&source.value)?;
        Some((module.clone(), module.exports.clone()))
    }

    pub(in crate::resolve) fn namespace_reexport_definition_module(
        &self,
        module: Rc<LinkedModule>,
        export: &LinkedExport,
    ) -> Rc<LinkedModule> {
        export
            .origin
            .as_deref()
            .and_then(|origin| origin.rsplit_once("::"))
            .and_then(|(path, _)| {
                self.linked_imports
                    .as_ref()?
                    .project
                    .module(Path::new(path))
            })
            .unwrap_or(module)
    }

    pub(in crate::resolve) fn report_namespace_reexport_kind(
        &mut self,
        source: &StringLiteral,
        imported: &str,
        type_only: bool,
        span: Span,
    ) {
        if !stdlib::is_std_specifier(&source.value) {
            return;
        }
        let expected = if type_only { "type" } else { "value" };
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "std-export-kind",
            format!(
                "`{imported}` from `{}` is not exported as a {expected} export",
                source.value
            ),
        ));
    }

    pub(in crate::resolve) fn collect_namespace_value(
        &mut self,
        namespace: &str,
        name: &Identifier,
        kind: BindingKind,
        constructible: bool,
        declaration: Option<NamespaceValueDeclaration>,
    ) {
        self.insert_namespace_member(
            namespace,
            name.name.clone(),
            QualifiedValue {
                kind,
                namespace: false,
                constructible,
                span: name.span,
                declaration,
                type_id: None,
            },
        );
    }

    pub(in crate::resolve) fn insert_namespace_member(
        &mut self,
        namespace: &str,
        name: String,
        value: QualifiedValue,
    ) {
        let existing = self
            .namespace_members
            .get(namespace)
            .and_then(|members| members.get(&name))
            .cloned();
        if let Some(mut existing) = existing {
            if let (
                Some(NamespaceValueDeclaration::Class {
                    canonical: existing_canonical,
                }),
                Some(NamespaceValueDeclaration::Class {
                    canonical: incoming_canonical,
                }),
            ) = (&existing.declaration, &value.declaration)
            {
                if existing.kind == value.kind && existing_canonical == incoming_canonical {
                    return;
                }
            }
            if existing.kind == BindingKind::Namespace && value.kind != BindingKind::Namespace {
                existing.kind = value.kind;
                existing.namespace = true;
                existing.constructible = value.constructible;
                existing.span = value.span;
                existing.declaration = value.declaration;
                existing.type_id = None;
                if let Some(member) = self
                    .namespace_members
                    .get_mut(namespace)
                    .and_then(|members| members.get_mut(&name))
                {
                    *member = existing;
                }
                return;
            }
            if value.kind == BindingKind::Namespace && existing.kind != BindingKind::Namespace {
                existing.namespace = true;
                if let Some(member) = self
                    .namespace_members
                    .get_mut(namespace)
                    .and_then(|members| members.get_mut(&name))
                {
                    *member = existing;
                }
                return;
            }
            if value.kind == BindingKind::Namespace && existing.kind == BindingKind::Namespace {
                return;
            }
            if namespace_value_kinds_conflict(existing.kind, value.kind) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    value.span,
                    "namespace-member-conflict",
                    format!(
                        "namespace member `{}.{name}` conflicts with its earlier definition as `{}` and cannot also be declared as `{}`",
                        display_namespace_path(namespace),
                        binding_kind_label(existing.kind),
                        binding_kind_label(value.kind)
                    ),
                ));
            } else if existing.kind == BindingKind::Function && value.kind == BindingKind::Function
            {
                if let (
                    Some(NamespaceValueDeclaration::Function(mut existing_contracts)),
                    Some(NamespaceValueDeclaration::Function(incoming_contracts)),
                ) = (existing.declaration, value.declaration)
                {
                    for incoming in incoming_contracts {
                        let signature = self
                            .function_signature(&incoming.type_parameters, &incoming.parameters);
                        if existing_contracts.iter().any(|contract| {
                            self.function_signature(&contract.type_parameters, &contract.parameters)
                                == signature
                        }) {
                            self.diagnostics.push(Diagnostic::error(
                                incoming.span,
                                format!(
                                    "duplicate function overload `{}.{name}` with the same parameter signature",
                                    display_namespace_path(namespace)
                                ),
                            ));
                            continue;
                        }
                        existing_contracts.push(incoming);
                    }
                    if let Some(member) = self
                        .namespace_members
                        .get_mut(namespace)
                        .and_then(|members| members.get_mut(&name))
                    {
                        member.type_id = None;
                        member.declaration =
                            Some(NamespaceValueDeclaration::Function(existing_contracts));
                    }
                }
            }
            return;
        }
        self.namespace_members
            .entry(namespace.to_owned())
            .or_default()
            .insert(name, value);
    }
}
