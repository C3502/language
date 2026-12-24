//! JavaScript emitter: export and bundle boundary emission.

use super::*;

impl Emitter {
    pub(super) fn register_export(&mut self, name: &str, expr: String) {
        if let Some(bundle) = &mut self.bundle {
            bundle
                .exports
                .push(BundleExport::Entry(name.to_owned(), expr));
        }
    }

    pub(super) fn relative_module_var(&self, source: &str) -> String {
        self.bundle
            .as_ref()
            .and_then(|bundle| bundle.imports.get(source).cloned())
            .unwrap_or_else(|| "void 0".to_owned())
    }

    pub(super) fn emit_bundle_export(&mut self, declaration: &ExportDeclaration) {
        match &declaration.kind {
            ExportKind::Declaration(inner) => {
                if crate::is_compile_time_statement(inner) {
                    return;
                }
                match &inner.kind {
                    StatementKind::Function(function) => {
                        self.emit_function(function, false);
                        self.register_export(&function.name.name, function.name.name.clone());
                    }
                    StatementKind::Class(class) => {
                        self.emit_class_declaration(class, false);
                        self.register_export(&class.name.name, class.name.name.clone());
                    }
                    StatementKind::Enum(enumeration) => {
                        self.emit_enum(enumeration, false);
                        self.register_export(&enumeration.name.name, enumeration.name.name.clone());
                    }
                    StatementKind::Namespace(namespace) => {
                        let name = namespace
                            .name
                            .segments
                            .first()
                            .map(|segment| segment.name.clone())
                            .unwrap_or_default();
                        self.emit_namespace(namespace, None, false, None);
                        self.register_export(&name, name.clone());
                    }
                    StatementKind::Variable(variable) => {
                        self.emit_variable(variable, false);
                        for declarator in &variable.declarations {
                            let mut names = Vec::new();
                            collect_binding_names(&declarator.pattern, &mut names);
                            for name in names {
                                self.register_export(&name, name.clone());
                            }
                        }
                    }
                    other => self.unsupported(
                        declaration.span,
                        format!("导出该声明（\u{60}{}\u{60}）", statement_kind_name(other)),
                    ),
                }
            }
            ExportKind::DefaultDeclaration(inner) => {
                if let StatementKind::Function(function) = &inner.kind {
                    self.emit_function(function, false);
                    self.register_export("default", function.name.name.clone());
                } else if let StatementKind::Class(class) = &inner.kind {
                    self.emit_class_declaration(class, false);
                    self.register_export("default", class.name.name.clone());
                } else if !crate::is_compile_time_statement(inner) {
                    self.emit_statement(inner);
                }
            }
            ExportKind::DefaultExpression(expression) => {
                let name = self.fresh("__tsp_default");
                let value = self.emit_expression(expression);
                self.line(&format!("const {name} = {value};"));
                self.register_export("default", name);
            }
            ExportKind::Named {
                is_type_only: true, ..
            }
            | ExportKind::All {
                is_type_only: true, ..
            } => {}
            ExportKind::Named {
                specifiers, source, ..
            } => {
                for specifier in specifiers {
                    if specifier.is_type_only {
                        continue;
                    }
                    let Some(local) = specifier.local.as_identifier() else {
                        self.unsupported(declaration.span, "以字符串命名的导出项");
                        continue;
                    };
                    if self.is_interface_name(&local.name) {
                        continue;
                    }
                    let exported = match &specifier.exported {
                        Some(ModuleExportName::Identifier(identifier)) => identifier.name.clone(),
                        Some(ModuleExportName::String(string)) => string.value.clone(),
                        None => local.name.clone(),
                    };
                    let expr = match source {
                        Some(source) => {
                            if self.target_export_is_compile_time(&source.value, &local.name) {
                                // The re-exported binding only exists at compile
                                // time, so it has no runtime export.
                                continue;
                            }
                            let module_var = self.relative_module_var(&source.value);
                            format!("{module_var}[{}]", js_string(&local.name))
                        }
                        None => {
                            if self.compile_time_names.contains(&local.name) {
                                // A local macro, type, interface or annotation
                                // has no runtime export.
                                continue;
                            }
                            self.render_identifier(&local.name)
                        }
                    };
                    self.register_export(&exported, expr);
                }
            }
            ExportKind::All {
                namespace, source, ..
            } => {
                if !self.target_module_is_compile_time_only(&source.value) {
                    let module_var = self.relative_module_var(&source.value);
                    match namespace {
                        Some(ModuleExportName::Identifier(identifier)) => {
                            self.register_export(&identifier.name, module_var);
                        }
                        Some(ModuleExportName::String(string)) => {
                            self.register_export(&string.value, module_var);
                        }
                        None => {
                            if let Some(bundle) = &mut self.bundle {
                                bundle.exports.push(BundleExport::Star(module_var));
                            }
                        }
                    }
                }
            }
        }
    }

    pub(super) fn emit_export_bundle_or_esm(&mut self, declaration: &ExportDeclaration) {
        match &declaration.kind {
            ExportKind::Named {
                specifiers, source, ..
            } => {
                let Some(source) = source else {
                    return;
                };
                let mut parts = Vec::new();
                for specifier in specifiers {
                    if specifier.is_type_only {
                        continue;
                    }
                    let Some(local) = specifier.local.as_identifier() else {
                        continue;
                    };
                    let exported = match &specifier.exported {
                        Some(ModuleExportName::Identifier(identifier)) => identifier.name.clone(),
                        Some(ModuleExportName::String(string)) => string.value.clone(),
                        None => local.name.clone(),
                    };
                    parts.push(format!("{} as {exported}", local.name));
                }
                if !parts.is_empty() {
                    self.line(&format!(
                        "export {{ {} }} from {};",
                        parts.join(", "),
                        js_string(&source.value)
                    ));
                }
            }
            ExportKind::All {
                namespace, source, ..
            } => match namespace {
                Some(ModuleExportName::Identifier(identifier)) => {
                    self.line(&format!(
                        "export * as {} from {};",
                        identifier.name,
                        js_string(&source.value)
                    ));
                }
                _ => {
                    self.line(&format!("export * from {};", js_string(&source.value)));
                }
            },
            ExportKind::DefaultDeclaration(inner) => {
                if let StatementKind::Function(function) = &inner.kind {
                    self.emit_function(function, false);
                    self.line(&format!("export default {};", function.name.name));
                } else if let StatementKind::Class(class) = &inner.kind {
                    self.emit_class_declaration(class, false);
                    self.line(&format!("export default {};", class.name.name));
                } else {
                    self.unsupported(declaration.span, "默认导出");
                }
            }
            ExportKind::DefaultExpression(expression) => {
                let value = self.emit_expression(expression);
                self.line(&format!("export default {value};"));
            }
            _ => {}
        }
    }

    pub(super) fn emit_export(&mut self, declaration: &ExportDeclaration) {
        if self.bundle.is_some() {
            self.emit_bundle_export(declaration);
            return;
        }
        match &declaration.kind {
            ExportKind::Declaration(inner) => {
                if crate::is_compile_time_statement(inner) {
                    return;
                }
                match &inner.kind {
                    StatementKind::Function(function) => self.emit_function(function, true),
                    StatementKind::Variable(variable) => self.emit_variable(variable, true),
                    StatementKind::Class(class) => self.emit_class_declaration(class, true),
                    StatementKind::Enum(enumeration) => self.emit_enum(enumeration, true),
                    StatementKind::Namespace(namespace) => {
                        self.emit_namespace(namespace, None, true, None)
                    }
                    other => self.unsupported(
                        declaration.span,
                        format!("导出该声明（\u{60}{}\u{60}）", statement_kind_name(other)),
                    ),
                }
            }
            ExportKind::Named {
                is_type_only: true, ..
            }
            | ExportKind::All {
                is_type_only: true, ..
            } => {}
            ExportKind::Named {
                specifiers, source, ..
            } if source.is_none() => {
                let mut parts = Vec::new();
                for specifier in specifiers {
                    if specifier.is_type_only {
                        continue;
                    }
                    let Some(local) = specifier.local.as_identifier() else {
                        self.unsupported(declaration.span, "以字符串命名的导出项");
                        continue;
                    };
                    if self.compile_time_names.contains(&local.name) {
                        // A local macro, type, interface or annotation has no
                        // runtime export.
                        continue;
                    }
                    if reserved_word(&local.name) {
                        self.reserved_reference(local.span, &local.name);
                    }
                    let exported = match &specifier.exported {
                        Some(ModuleExportName::Identifier(identifier)) => {
                            Some(identifier.name.clone())
                        }
                        Some(ModuleExportName::String(string)) => Some(string.value.clone()),
                        None => None,
                    };
                    match exported {
                        Some(exported) if exported != local.name => {
                            parts.push(format!("{} as {exported}", local.name));
                        }
                        _ => parts.push(local.name.clone()),
                    }
                }
                if !parts.is_empty() {
                    self.line(&format!("export {{ {} }};", parts.join(", ")));
                }
            }
            ExportKind::Named { .. }
            | ExportKind::All { .. }
            | ExportKind::DefaultDeclaration(_)
            | ExportKind::DefaultExpression(_) => {
                self.emit_export_bundle_or_esm(declaration);
            }
        }
    }
}
