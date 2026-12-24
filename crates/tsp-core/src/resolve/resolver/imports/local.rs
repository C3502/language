//! Resolver import submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn predeclare_import(&mut self, import: &ImportDeclaration) {
        let scope = self.scopes.last_mut().expect("scope exists");
        if import.is_type_only {
            scope.type_only_imports.extend(
                import_type_bindings(import)
                    .into_iter()
                    .map(|local| local.name.clone()),
            );
        } else {
            scope.type_only_imports.extend(
                import
                    .named_imports
                    .iter()
                    .filter(|specifier| specifier.is_type_only)
                    .filter_map(|specifier| {
                        specifier
                            .local
                            .as_ref()
                            .or_else(|| specifier.imported.as_identifier())
                    })
                    .map(|local| local.name.clone()),
            );
        }
        if let Some(exports) = stdlib::module_exports(&import.source.value) {
            let is_core = import.source.value == "std";
            let declaration_module =
                crate::project::standard_declaration_module(&import.source.value);
            for export in exports {
                if export.has_type() && standard_type_utility_name(export.name).is_some() {
                    self.standard_type_identities.insert(export.name.to_owned());
                }
            }
            if let Some(default_import) = &import.default_import {
                self.diagnostics.push(Diagnostic::error_with_code(
                    default_import.span,
                    "unknown-std-export",
                    format!(
                        "standard module `{}` has no default export",
                        import.source.value
                    ),
                ));
            }

            if let Some(namespace_import) = &import.namespace_import {
                self.std_namespaces.insert(
                    namespace_import.name.clone(),
                    StdNamespaceImport {
                        specifier: import.source.value.clone(),
                        exports,
                        has_value: !import.is_type_only,
                    },
                );
                if let Some(module) = declaration_module.as_ref().filter(|_| !is_core) {
                    self.register_linked_module_types(module);
                    let public = exports
                        .iter()
                        .filter_map(|export| {
                            let mut declaration = linked_std_declaration_export(module, export)?;
                            if import.is_type_only {
                                declaration.value = None;
                            }
                            (declaration.ty.is_some() || declaration.value.is_some())
                                .then(|| (export.name.to_owned(), declaration))
                        })
                        .collect();
                    self.predeclare_linked_namespace_import(
                        namespace_import,
                        module,
                        &LinkedNamespace { members: public },
                        import.is_type_only,
                    );
                } else {
                    if !self.declare_import_namespace(namespace_import, !import.is_type_only) {
                        return;
                    }
                    if let Some(module) = &declaration_module {
                        let members = exports
                            .iter()
                            .filter(|export| stdlib::core_export_uses_declaration(export.name))
                            .filter_map(|export| {
                                Some((
                                    export.name.to_owned(),
                                    linked_std_declaration_export(module, export)?,
                                ))
                            })
                            .collect();
                        self.materialize_linked_namespace(
                            &namespace_import.name,
                            &LinkedNamespace { members },
                            module,
                            !import.is_type_only,
                        );
                    }
                    for export in exports {
                        if let Some(members) = export.enum_members {
                            self.enums.insert(
                                format!("{}.{}", namespace_import.name, export.name),
                                EnumInfo::from_std(
                                    export.name,
                                    members,
                                    export.type_parameter_names,
                                ),
                            );
                        }
                    }
                }
            }

            for specifier in &import.named_imports {
                let imported = module_export_name(&specifier.imported);
                let local = specifier
                    .local
                    .as_ref()
                    .or_else(|| specifier.imported.as_identifier());
                let Some(export) = exports.iter().find(|export| export.name == imported) else {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        local.map_or(specifier.span, |local| local.span),
                        "unknown-std-export",
                        format!(
                            "standard module `{}` does not export `{imported}`",
                            import.source.value
                        ),
                    ));
                    continue;
                };

                let Some(local) = local else {
                    continue;
                };
                let is_type_import = import.is_type_only || specifier.is_type_only;
                if is_type_import && !export.has_type() {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        local.span,
                        "std-value-only-type-import",
                        format!(
                            "`{imported}` is a value-only export of `{}` and cannot be imported with `type`",
                            import.source.value
                        ),
                    ));
                    continue;
                }
                if !is_type_import
                    && export.kind == stdlib::StdExportKind::Type
                    && import.source.value != "std/operator"
                {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        local.span,
                        "std-type-only-import",
                        format!(
                            "`{imported}` is a type-only export of `{}`; use `import type`",
                            import.source.value
                        ),
                    ));
                    continue;
                }
                if export.has_type() && standard_type_utility_name(export.name).is_some() {
                    self.standard_type_identities.insert(export.name.to_owned());
                }

                if let Some((module, declaration)) = declaration_module
                    .as_ref()
                    .filter(|_| {
                        (!is_core || stdlib::core_export_uses_declaration(export.name))
                            && export.name != "Awaitable"
                    })
                    .and_then(|module| {
                        Some((
                            module.clone(),
                            linked_std_declaration_export(module, export)?,
                        ))
                    })
                {
                    self.predeclare_linked_named_import(
                        local,
                        LinkedImport {
                            module,
                            export: declaration,
                            type_only: is_type_import,
                        },
                    );
                    continue;
                }

                if export.has_type() {
                    let arity = export
                        .type_arguments
                        .map(|(required, total)| TypeArity { required, total });
                    let kind = if self.annotation_semantics.is_annotation_name(export.name) {
                        TypeBindingKind::Annotation
                    } else {
                        TypeBindingKind::Import
                    };
                    if self.declare_type_name(local, kind, arity) {
                        self.set_type_binding_canonical(&local.name, Some(export.name.to_owned()));
                    }
                    if let Some(members) = export.enum_members {
                        let info =
                            EnumInfo::from_std(export.name, members, export.type_parameter_names);
                        self.enums.insert(local.name.clone(), info.clone());
                        self.enums.entry(export.name.to_owned()).or_insert(info);
                    }
                }
                if !is_type_import {
                    let value_kind = if export.kind.is_builtin_macro() {
                        BindingKind::Macro
                    } else if self.annotation_semantics.is_annotation_name(&local.name) {
                        BindingKind::Annotation
                    } else {
                        BindingKind::Import
                    };
                    self.declare(local, value_kind, true);
                    if export.constructible {
                        self.mark_binding_constructible(&local.name);
                    }
                }
            }
            return;
        }

        if stdlib::is_std_specifier(&import.source.value) {
            self.diagnostics.push(Diagnostic::error_with_code(
                import.source.span,
                "unknown-std-module",
                format!("unknown standard module `{}`", import.source.value),
            ));
            return;
        }

        if self.linked_imports.is_some() {
            self.predeclare_linked_import(import);
            return;
        }

        for local in import_bindings(import) {
            self.declare(local, BindingKind::Import, false);
        }
        for local in import_type_bindings(import) {
            self.declare_type_name(local, TypeBindingKind::Import, None);
        }
        for local in import_bindings(import) {
            self.mark_binding_constructible(&local.name);
        }
    }

    pub(in crate::resolve) fn declare_import_namespace(
        &mut self,
        namespace: &Identifier,
        has_value: bool,
    ) -> bool {
        let duplicate = self.scopes.last().is_some_and(|scope| {
            scope.values.contains_key(&namespace.name) || scope.types.contains_key(&namespace.name)
        });
        if duplicate {
            self.diagnostics.push(Diagnostic::error(
                namespace.span,
                format!("duplicate binding `{}`", namespace.name),
            ));
            return false;
        }
        self.declare_type_name(namespace, TypeBindingKind::Namespace, None);
        if has_value {
            self.declare(namespace, BindingKind::Import, true);
        }
        true
    }
}
