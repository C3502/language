//! Resolver import submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn register_linked_module_types(&mut self, module: &LinkedModule) {
        if !self.registered_linked_modules.insert(module.path.clone()) {
            return;
        }
        for origin in &module.quote_modules {
            match origin {
                QuoteModule::Local => self.register_quote_module_types(module),
                QuoteModule::Linked(path) => {
                    if let Some(definition) = self
                        .linked_imports
                        .as_ref()
                        .and_then(|imports| imports.project.quote_module(path))
                    {
                        self.register_quote_module_types(&definition);
                    }
                }
                QuoteModule::Prelude | QuoteModule::Unlinked(_) | QuoteModule::CompileTimeOnly => {}
            }
        }
        let prefix = self
            .import_type_query_names
            .get(&*module.path.to_string_lossy())
            .cloned();
        if let Some(prefix) = prefix {
            let namespace = LinkedNamespace {
                members: module.exports.clone(),
            };
            self.register_linked_module_type_query_members(&prefix, &namespace, module);
        }
        for ty in module.local_types() {
            self.register_linked_type(ty, module);
        }
        for export in module.exports.values() {
            self.register_linked_export_types(export, module);
            if let Some(namespace) = &export.namespace {
                self.register_linked_namespace_types(namespace, module);
            }
        }
    }

    pub(in crate::resolve) fn register_linked_namespace_types(
        &mut self,
        namespace: &LinkedNamespace,
        module: &LinkedModule,
    ) {
        let prefix = self
            .import_type_query_names
            .get(&*module.path.to_string_lossy())
            .cloned();
        if let Some(prefix) = prefix {
            self.register_linked_module_type_query_members(&prefix, namespace, module);
        }
        for export in namespace.members.values() {
            self.register_linked_export_types(export, module);
            if let Some(nested) = &export.namespace {
                self.register_linked_namespace_types(nested, module);
            }
        }
    }

    pub(in crate::resolve) fn register_linked_export_types(
        &mut self,
        export: &LinkedExport,
        module: &LinkedModule,
    ) {
        let Some(ty) = &export.ty else {
            return;
        };
        if !matches!(ty, LinkedType::Namespace(_)) {
            self.register_linked_type(ty, module);
        }
    }

    pub(in crate::resolve) fn register_linked_namespace_member_module(
        &mut self,
        origin: Option<&str>,
        module: &LinkedModule,
    ) -> Option<Rc<LinkedModule>> {
        let definition = crate::project::type_definition_module(
            origin?,
            self.linked_imports.as_ref().map(|imports| &imports.project),
        )?;
        if definition.path == module.path {
            return None;
        }
        self.register_linked_module_types(&definition);
        Some(definition)
    }

    pub(in crate::resolve) fn register_linked_module_type_query_members(
        &mut self,
        prefix: &str,
        namespace: &LinkedNamespace,
        module: &LinkedModule,
    ) {
        for (name, export) in &namespace.members {
            let path = join_namespace_path(prefix, name);
            if let Some(ty) = &export.ty {
                self.register_linked_type(ty, module);
                self.qualified_types.insert(
                    path.clone(),
                    TypeBinding {
                        span: export_span(export),
                        kind: match ty {
                            LinkedType::Class { .. } => TypeBindingKind::Class,
                            LinkedType::Annotation { .. } => TypeBindingKind::Annotation,
                            LinkedType::Interface { .. } => TypeBindingKind::Interface,
                            LinkedType::Enum { .. } => TypeBindingKind::Enum,
                            LinkedType::TypeAlias { .. } => TypeBindingKind::TypeAlias,
                            LinkedType::Namespace(_) => TypeBindingKind::Namespace,
                        },
                        arity: linked_type_arity(ty),
                        canonical: ty.canonical().map(str::to_owned),
                    },
                );
            }
            if let Some(nested) = &export.namespace {
                self.register_linked_module_type_query_members(&path, nested, module);
            }
        }
    }

    pub(in crate::resolve) fn register_linked_type(
        &mut self,
        ty: &LinkedType,
        module: &LinkedModule,
    ) {
        let definition = self.register_linked_namespace_member_module(ty.canonical(), module);
        let module = definition.as_deref().unwrap_or(module);
        if module.path.to_string_lossy().starts_with("<std:") {
            if let Some(canonical) = ty.canonical() {
                self.standard_type_identities.insert(canonical.to_owned());
            }
        }
        match ty {
            LinkedType::Annotation {
                declaration,
                canonical,
            } => {
                self.register_annotation_properties(canonical, declaration, Some(module));
                self.insert_qualified_type_binding(
                    canonical,
                    declaration.name.span,
                    TypeBindingKind::Annotation,
                    linked_type_arity(ty),
                );
            }
            LinkedType::Class {
                declaration,
                canonical,
            } => {
                if self.classes.contains_key(canonical) {
                    self.apply_linked_class_returns(canonical, Some(canonical));
                    return;
                }
                let mut declaration = self.rewrite_linked_class(declaration, module);
                declaration.name.name = canonical.clone();
                self.register_class(
                    canonical,
                    DescriptorCallable {
                        origin: canonical.clone(),
                        span: declaration.span,
                    },
                    declaration.is_abstract,
                    declaration.extends.as_ref(),
                    &declaration.type_parameters,
                    &declaration.implements,
                    &declaration.members,
                );
                self.apply_linked_class_returns(canonical, Some(canonical));
                self.qualified_types.insert(
                    canonical.clone(),
                    TypeBinding {
                        span: declaration.name.span,
                        kind: TypeBindingKind::Class,
                        arity: Some(type_parameter_arity(&declaration.type_parameters)),
                        canonical: Some(canonical.clone()),
                    },
                );
            }
            LinkedType::Interface {
                declaration,
                canonical,
            } => {
                if self.interfaces.contains_key(canonical) {
                    return;
                }
                let mut declaration = self.rewrite_linked_interface(declaration, module);
                declaration.name.name = canonical.clone();
                self.register_interface_in_module(&declaration, Some(module));
                self.qualified_types.insert(
                    canonical.clone(),
                    TypeBinding {
                        span: declaration.name.span,
                        kind: TypeBindingKind::Interface,
                        arity: Some(type_parameter_arity(&declaration.type_parameters)),
                        canonical: Some(canonical.clone()),
                    },
                );
            }
            LinkedType::Enum {
                declaration,
                canonical,
            } => {
                if self.enums.contains_key(canonical) {
                    return;
                }
                let category = self.enum_category(declaration, Some(module));
                let mut declaration = self.rewrite_linked_enum(declaration, module, category);
                declaration.name.name = canonical.clone();
                self.register_enum(&declaration, category);
                self.qualified_types.insert(
                    canonical.clone(),
                    TypeBinding {
                        span: declaration.name.span,
                        kind: TypeBindingKind::Enum,
                        arity: Some(type_parameter_arity(&declaration.type_parameters)),
                        canonical: Some(canonical.clone()),
                    },
                );
            }
            LinkedType::TypeAlias {
                declaration,
                canonical,
            } => {
                let mut declaration = self.rewrite_linked_type_alias(declaration, module);
                declaration.name.name = canonical.clone();
                self.qualified_type_aliases
                    .entry(canonical.clone())
                    .or_insert(declaration.clone());
                self.qualified_types
                    .entry(canonical.clone())
                    .or_insert(TypeBinding {
                        span: declaration.name.span,
                        kind: TypeBindingKind::TypeAlias,
                        arity: Some(type_parameter_arity(&declaration.type_parameters)),
                        canonical: Some(canonical.clone()),
                    });
            }
            LinkedType::Namespace(_) => {}
        }
    }
}
