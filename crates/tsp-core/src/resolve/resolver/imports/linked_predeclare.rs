//! Resolver import submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn initialize_import(&mut self, import: &ImportDeclaration) {
        if stdlib::is_std_specifier(&import.source.value) {
            return;
        }
        for local in import_bindings(import) {
            if self.type_only_import_names.contains(&local.name) {
                continue;
            }
            if self.current_scope_contains(&local.name) {
                self.initialize_binding_if_kind(local, BindingKind::Import);
            } else {
                self.declare(local, BindingKind::Import, true);
            }
        }
    }

    pub(in crate::resolve) fn predeclare_linked_import(&mut self, import: &ImportDeclaration) {
        let Some(environment) = self.linked_imports.clone() else {
            return;
        };

        if let Some(default) = &import.default_import {
            if let Some(binding) = environment.named.get(&default.name).cloned() {
                self.predeclare_linked_named_import(default, binding);
            } else {
                self.declare_missing_linked_import(default, import.is_type_only);
            }
        }

        for specifier in &import.named_imports {
            let local = specifier
                .local
                .as_ref()
                .or_else(|| specifier.imported.as_identifier());
            let Some(local) = local else {
                continue;
            };
            if let Some(binding) = environment.named.get(&local.name).cloned() {
                self.predeclare_linked_named_import(local, binding);
            } else {
                let type_only = import.is_type_only || specifier.is_type_only;
                self.declare_missing_linked_import(local, type_only);
            }
        }

        if let Some(namespace) = &import.namespace_import {
            if let Some(binding) = environment.namespaces.get(&namespace.name) {
                self.predeclare_linked_namespace_import(
                    namespace,
                    &binding.module,
                    &LinkedNamespace {
                        members: binding.module.exports.clone(),
                    },
                    binding.type_only,
                );
            } else {
                self.declare_type_name(namespace, TypeBindingKind::Import, None);
            }
        }
    }

    pub(in crate::resolve) fn declare_missing_linked_import(
        &mut self,
        local: &Identifier,
        type_only: bool,
    ) {
        if type_only {
            self.declare_type_name(local, TypeBindingKind::Import, None);
            self.type_only_import_names.insert(local.name.clone());
            return;
        }
        self.declare(local, BindingKind::Import, true);
        self.declare_type_name(local, TypeBindingKind::Import, None);
        self.mark_binding_constructible(&local.name);
    }

    pub(in crate::resolve) fn predeclare_linked_namespace_import(
        &mut self,
        local: &Identifier,
        module: &LinkedModule,
        namespace: &LinkedNamespace,
        type_only: bool,
    ) {
        self.import_type_query_names.insert(
            module.path.to_string_lossy().into_owned(),
            local.name.clone(),
        );
        if !self.declare_import_namespace(local, !type_only) {
            return;
        }
        self.register_linked_module_types(module);
        if type_only {
            self.type_only_import_names.insert(local.name.clone());
            self.type_only_namespaces.insert(local.name.clone());
        } else {
            self.readonly_namespace_roots.insert(local.name.clone());
        }
        self.materialize_linked_namespace(&local.name, namespace, module, !type_only);
    }

    pub(in crate::resolve) fn predeclare_linked_named_import(
        &mut self,
        local: &Identifier,
        import: LinkedImport,
    ) {
        self.register_linked_module_types(&import.module);
        if let Some(ty) = import.export.ty.clone() {
            self.record_runtime_type_import(&ty, import.type_only);
            self.declare_linked_type_binding(local, &ty, &import.module);
        }
        if import.type_only || (import.export.value.is_none() && import.export.has_type()) {
            self.type_only_import_names.insert(local.name.clone());
            if let Some(namespace) = import.export.namespace.clone() {
                self.materialize_linked_namespace(&local.name, &namespace, &import.module, false);
            }
            return;
        }

        let origin = import.export.origin.clone();
        match import.export.value.clone() {
            Some(LinkedValue::Functions(functions)) => {
                let mut declared = false;
                for function in functions {
                    let mut function = self.rewrite_linked_function(&function, &import.module);
                    function.name = local.clone();
                    declared |= self.declare_linked_function_import(&function, origin.as_deref());
                }
                if declared {
                    self.apply_linked_function_returns(&local.name, origin.as_deref());
                    self.refresh_function_import_type(&local.name);
                }
            }
            Some(LinkedValue::Class { canonical, .. }) => {
                self.declare(local, BindingKind::Import, true);
                let constructible = std_prelude_class_name(&canonical).is_none_or(|name| {
                    stdlib::export("std", name).is_some_and(|export| export.constructible)
                });
                if constructible {
                    self.mark_binding_constructible(&local.name);
                }
                let constructor = self.constructor_static_type(&canonical);
                self.set_binding_type(&local.name, Some(constructor));
            }
            Some(LinkedValue::Enum { canonical, .. }) => {
                self.declare(local, BindingKind::Import, true);
                let enum_type = self.intern_type(StaticType::Enum(canonical));
                self.set_binding_type(&local.name, Some(enum_type));
            }
            Some(LinkedValue::Annotation(_)) => {
                self.declare(local, BindingKind::Annotation, true);
            }
            Some(LinkedValue::Macro(_)) => {
                self.declare(local, BindingKind::Macro, true);
            }
            Some(LinkedValue::Variable {
                kind,
                type_node,
                initializer,
            }) => {
                self.declare(local, BindingKind::Import, true);
                let type_id = self.linked_value_static_type(
                    &LinkedValue::Variable {
                        kind,
                        type_node,
                        initializer,
                    },
                    &import.module,
                    origin.as_deref(),
                );
                self.set_binding_type(&local.name, type_id);
            }
            Some(LinkedValue::Namespace) => {
                self.declare(local, BindingKind::Namespace, true);
                if let Some(module) = self.reexported_module(origin.as_deref()) {
                    let type_id = self.module_namespace_type(&module);
                    self.set_binding_type(&local.name, Some(type_id));
                }
            }
            Some(LinkedValue::Expression(expression)) => {
                self.declare(local, BindingKind::Import, true);
                let type_id = self.linked_value_static_type(
                    &LinkedValue::Expression(expression),
                    &import.module,
                    origin.as_deref(),
                );
                self.set_binding_type(&local.name, type_id);
            }
            None => {}
        }

        if let Some(namespace) = import.export.namespace {
            self.materialize_linked_namespace(&local.name, &namespace, &import.module, true);
        }
    }

    pub(in crate::resolve) fn declare_linked_type_binding(
        &mut self,
        local: &Identifier,
        ty: &LinkedType,
        module: &LinkedModule,
    ) {
        let kind = match ty {
            LinkedType::Class { .. } => TypeBindingKind::Class,
            LinkedType::Annotation { .. } => TypeBindingKind::Annotation,
            LinkedType::Interface { .. } => TypeBindingKind::Interface,
            LinkedType::Enum { .. } => TypeBindingKind::Enum,
            LinkedType::TypeAlias { .. } => TypeBindingKind::TypeAlias,
            LinkedType::Namespace(_) => TypeBindingKind::Namespace,
        };
        let arity = ty
            .arity()
            .map(|(required, total)| TypeArity { required, total });
        self.register_linked_type(ty, module);
        if !self.declare_type_name(local, kind, arity) {
            return;
        }
        self.set_type_binding_canonical(&local.name, ty.canonical().map(str::to_owned));
        if let LinkedType::TypeAlias { canonical, .. } = ty {
            let mut alias = self.qualified_type_aliases[canonical].clone();
            alias.name = local.clone();
            self.record_type_alias(&alias);
            self.record_generic_type_parameters(&local.name, &alias.type_parameters);
        }
    }
}
