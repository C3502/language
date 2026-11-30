use super::*;

impl ModuleInitializationAnalyzer<'_> {
    pub(super) fn check_extension_initialization(
        &self,
        entries: &[usize],
        extensions: &[GlobalInterfaceExtension],
        diagnostics: &mut Vec<ProjectDiagnostic>,
    ) {
        let mut requirements = HashMap::<usize, Vec<(String, RuntimeBindingKey)>>::new();
        let mut constants = HashMap::new();
        for extension in extensions {
            let owner = self.by_path[&extension.module];
            for member in &extension.interface.members {
                let (InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method)) = &member.kind
                else {
                    continue;
                };
                let Some(body) = &method.body else { continue };
                let name = member_name_key(&method.name).unwrap_or_else(|| "[computed]".into());
                for binding in
                    self.extension_captures(owner, &method.parameters, body, &mut constants)
                {
                    requirements
                        .entry(owner)
                        .or_default()
                        .push((format!("{}.{name}", extension.name()), binding));
                }
            }
        }
        if requirements.is_empty() {
            return;
        }
        for &entry in entries {
            let mut runtime = HashSet::new();
            let mut pending = vec![entry];
            while let Some(module) = pending.pop() {
                if runtime.insert(module) {
                    pending.extend(&self.runtime_dependencies[module]);
                }
            }
            // Trace static visibility from this entry, remembering the import
            // which first left its initialized graph. An ordinary path through
            // another barrel or a side-effect import also satisfies the capture.
            let mut pending = vec![(entry, None::<(usize, Span)>)];
            let mut seen = HashSet::new();
            while let Some((module, boundary)) = pending.pop() {
                if !seen.insert(module) {
                    continue;
                }
                if let (Some(captures), Some((importer, span))) =
                    (requirements.get(&module), boundary)
                {
                    for (method, binding) in captures {
                        if runtime.contains(&binding.module) {
                            continue;
                        }
                        let issue = ProjectDiagnostic {
                            path: self.modules[importer].path.clone(),
                            diagnostic: Diagnostic::error_with_code(span, "global-extension-runtime-import",
                                format!("global extension `{method}` requires initialized binding `{}` from `{}`; add a runtime import", binding.name, self.modules[binding.module].path.display())),
                        };
                        if !diagnostics.contains(&issue) {
                            diagnostics.push(issue);
                        }
                    }
                }
                for dep in &self.modules[module].static_dependencies {
                    let ModuleDependencyTarget::Project(path) = &dep.target else {
                        continue;
                    };
                    let Some(&target) = self.by_path.get(path) else {
                        continue;
                    };
                    let boundary = if runtime.contains(&target) {
                        None
                    } else {
                        boundary.or(Some((module, dep.span)))
                    };
                    pending.push((target, boundary));
                }
            }
        }
    }

    fn extension_captures(
        &self,
        owner: usize,
        parameters: &[Parameter],
        body: &BlockStatement,
        constants: &mut HashMap<usize, HashSet<String>>,
    ) -> Vec<RuntimeBindingKey> {
        let mut captures = Vec::new();
        let mut visited = HashSet::new();
        let mut pending = vec![(owner, parameters, body)];
        while let Some((module, parameters, body)) = pending.pop() {
            for path in crate::macros::callable_value_references(parameters, body) {
                let Some(binding) = self.extension_binding(module, &path) else {
                    continue;
                };
                if !visited.insert(binding.clone()) {
                    continue;
                }
                if let Some(function) =
                    self.local_function_declaration(binding.module, &binding.name)
                {
                    pending.push((binding.module, &function.parameters, &function.body));
                } else if !constants
                    .entry(binding.module)
                    .or_insert_with(|| {
                        crate::annotations::link_time_scalar_constants(
                            &self.modules[binding.module].ast,
                        )
                    })
                    .contains(&binding.name)
                {
                    captures.push(binding);
                }
            }
        }
        captures
    }

    fn extension_binding(&self, module: usize, path: &[String]) -> Option<RuntimeBindingKey> {
        let name = path.first()?;
        let imports = &self.runtime_imports[module];
        if let Some(&target) = imports.namespaces.get(name) {
            if let Some(binding) = path
                .get(1)
                .and_then(|member| self.resolve_export_binding(target, member, &mut HashSet::new()))
            {
                return Some(binding);
            }
            return Some(RuntimeBindingKey {
                module: target,
                name: "<namespace>".into(),
            });
        }
        if let Some(binding) = self.resolve_local_value_binding(module, name, &mut HashSet::new()) {
            return Some(binding);
        }
        if let Some(import) = imports.named.get(name) {
            return Some(RuntimeBindingKey {
                module: import.target,
                name: import.imported.clone(),
            });
        }
        self.modules[module].ast.statements.iter().any(|stmt| {
            matches!(&stmt.kind, StatementKind::Using(using) if using.declarations.iter().any(|decl| decl.name.name == *name))
        }).then(|| RuntimeBindingKey { module, name: name.clone() })
    }
}
