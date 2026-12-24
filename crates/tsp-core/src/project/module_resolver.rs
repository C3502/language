//! Project: module resolver.

use super::*;

pub fn normalize_project_path(path: &Path) -> PathBuf {
    normalize_path(path)
}

pub(super) struct ModuleResolver<'a> {
    pub(super) modules: &'a [ProjectModule],
    pub(super) by_path: &'a HashMap<PathBuf, usize>,
    pub(super) invalid_paths: HashSet<&'a Path>,
    pub(super) diagnostics: &'a mut Vec<ProjectDiagnostic>,
    pub(super) exports: &'a [BTreeMap<String, NamespaceCandidate>],
    pub(super) namespace_imports: HashMap<PathBuf, HashMap<String, NamespaceImportBinding>>,
    pub(super) public_namespace_imports: HashMap<PathBuf, Vec<ModuleNamespaceImport>>,
    pub(super) dependencies: HashMap<PathBuf, ModuleDependencies>,
    pub(super) source_cache: HashMap<(PathBuf, String, Span), ModuleDependencyTarget>,
    pub(super) static_paths: ConstantStrings<'a>,
}

impl ModuleResolver<'_> {
    pub(super) fn check_imports(&mut self, module: &ProjectModule) {
        for import in &module.index.imports {
            let resolved =
                self.resolve_dependency(module, &import.source.value, import.source.span);
            if let Some(namespace) = &import.namespace_import {
                self.public_namespace_imports
                    .entry(module.path.clone())
                    .or_default()
                    .push(ModuleNamespaceImport {
                        local: namespace.name.clone(),
                        specifier: import.source.value.clone(),
                        span: namespace.span,
                        type_only: import.is_type_only,
                        target: resolved.clone(),
                    });
            }
            let Some(target) = self.target_index(&resolved) else {
                continue;
            };
            if let Some(default) = &import.default_import {
                self.require_export(
                    module,
                    target,
                    "default",
                    import.is_type_only,
                    default.span,
                    &format!("default import `{}`", default.name),
                );
            }
            if let Some(namespace) = &import.namespace_import {
                self.namespace_imports
                    .entry(module.path.clone())
                    .or_default()
                    .insert(
                        namespace.name.clone(),
                        NamespaceImportBinding {
                            target,
                            has_value: !import.is_type_only,
                        },
                    );
            }
            for specifier in &import.named_imports {
                let imported = module_export_name(&specifier.imported);
                let type_only = import.is_type_only || specifier.is_type_only;
                let local = specifier
                    .local
                    .as_ref()
                    .map_or_else(|| imported.clone(), |local| local.name.clone());
                self.require_export(
                    module,
                    target,
                    &imported,
                    type_only,
                    specifier.imported.span(),
                    &format!("import `{local}`"),
                );
            }
        }
    }

    pub(super) fn check_reexports(&mut self, module: &ProjectModule, index: &ModuleIndex) {
        for reexport in index.reexports.iter().chain(&index.local_reexports) {
            let Some(target) = self.resolve_source(module, &reexport.source, reexport.span) else {
                continue;
            };
            self.require_export(
                module,
                target,
                &reexport.imported,
                reexport.type_only,
                reexport.span,
                &format!("re-export `{}`", reexport.exported),
            );
        }
        for star in &index.star_exports {
            self.resolve_source(module, &star.source, star.span);
        }
        for namespace in &index.namespace_reexports {
            self.resolve_source(module, &namespace.source, namespace.span);
        }
    }

    pub(super) fn collect_static_dependencies(
        &mut self,
        module: &ProjectModule,
        index: &ModuleIndex,
    ) {
        for import in &index.imports {
            let target = self.resolve_dependency(module, &import.source.value, import.source.span);
            let kind = if import_is_type_only(import) {
                ModuleDependencyKind::TypeOnly
            } else if self.imports_only_macros(import, &target) {
                ModuleDependencyKind::MacroOnly
            } else {
                ModuleDependencyKind::Static
            };
            self.record_static_dependency(
                module,
                &import.source.value,
                import.source.span,
                kind,
                target,
            );
        }
        for reexport in &index.reexports {
            let target = self.resolve_dependency(module, &reexport.source, reexport.span);
            let kind = if reexport.type_only {
                ModuleDependencyKind::TypeOnly
            } else if self.is_macro_export(&target, &reexport.source, &reexport.imported) {
                ModuleDependencyKind::MacroOnly
            } else {
                ModuleDependencyKind::Static
            };
            self.record_static_dependency(module, &reexport.source, reexport.span, kind, target);
        }
        for star in &index.star_exports {
            let target = self.resolve_dependency(module, &star.source, star.span);
            self.record_static_dependency(
                module,
                &star.source,
                star.span,
                if star.type_only {
                    ModuleDependencyKind::TypeOnly
                } else {
                    ModuleDependencyKind::Static
                },
                target,
            );
        }
        for namespace in &index.namespace_reexports {
            let target = self.resolve_dependency(module, &namespace.source, namespace.span);
            self.record_static_dependency(
                module,
                &namespace.source,
                namespace.span,
                if namespace.type_only {
                    ModuleDependencyKind::TypeOnly
                } else {
                    ModuleDependencyKind::Static
                },
                target,
            );
        }
    }

    pub(super) fn imports_only_macros(
        &self,
        import: &ImportDeclaration,
        target: &ModuleDependencyTarget,
    ) -> bool {
        if import.namespace_import.is_some() {
            return false;
        }
        let mut names = import
            .default_import
            .iter()
            .map(|_| "default".to_owned())
            .chain(
                import
                    .named_imports
                    .iter()
                    .filter(|specifier| !specifier.is_type_only)
                    .map(|specifier| module_export_name(&specifier.imported)),
            )
            .peekable();
        names.peek().is_some()
            && names.all(|name| self.is_macro_export(target, &import.source.value, &name))
    }

    pub(super) fn is_macro_export(
        &self,
        target: &ModuleDependencyTarget,
        source: &str,
        name: &str,
    ) -> bool {
        if let Some(index) = self.target_index(target) {
            return export_is_macro(&self.exports[index], name);
        }
        *target == ModuleDependencyTarget::StandardLibrary
            && crate::stdlib::export(source, name)
                .is_some_and(|export| export.kind.is_builtin_macro())
    }

    pub(super) fn record_static_dependency(
        &mut self,
        module: &ProjectModule,
        specifier: &str,
        span: Span,
        kind: ModuleDependencyKind,
        target: ModuleDependencyTarget,
    ) {
        self.dependencies
            .entry(module.path.clone())
            .or_default()
            .static_dependencies
            .push(ModuleDependency {
                specifier: specifier.to_owned(),
                span,
                kind,
                target,
            });
    }

    pub(super) fn record_dynamic_dependency(
        &mut self,
        module: &ProjectModule,
        specifier: &str,
        span: Span,
        target: ModuleDependencyTarget,
    ) {
        self.dependencies
            .entry(module.path.clone())
            .or_default()
            .dynamic_dependencies
            .push(ModuleDependency {
                specifier: specifier.to_owned(),
                span,
                kind: ModuleDependencyKind::Dynamic,
                target,
            });
    }

    pub(super) fn target_index(&self, target: &ModuleDependencyTarget) -> Option<usize> {
        let ModuleDependencyTarget::Project(path) = target else {
            return None;
        };
        self.by_path.get(path).copied()
    }

    pub(super) fn check_module_expressions(&mut self, module: &ProjectModule) {
        let bindings = self
            .namespace_imports
            .get(&module.path)
            .cloned()
            .unwrap_or_default();
        let file = module.file.clone();
        self.visit_statements(module, &file.statements, &bindings);
    }

    pub(super) fn check_namespace_member(
        &mut self,
        from: &ProjectModule,
        binding: &NamespaceImportBinding,
        local: &str,
        member: &str,
        type_only: bool,
        span: Span,
    ) -> bool {
        let target_path = self.modules[binding.target].path.clone();
        match self.lookup_export(binding.target, member, type_only) {
            ExportLookup::Available => {
                if !type_only && !binding.has_value {
                    self.diagnostics.push(ProjectDiagnostic {
                        path: from.path.clone(),
                        diagnostic: Diagnostic::error_with_code(span, "module-export-kind", format!(
                            "namespace import `{local}` is type-only and cannot access `{member}` as a value"
                        )),
                    });
                    return false;
                }
                true
            }
            ExportLookup::WrongKind => {
                let expected = if type_only { "type" } else { "value" };
                self.diagnostics.push(ProjectDiagnostic {
                    path: from.path.clone(),
                    diagnostic: Diagnostic::error_with_code(
                        span,
                        "module-export-kind",
                        format!(
                            "`{member}` from `{}` is not exported as a {expected} export for namespace import `{local}`",
                            target_path.display()
                        ),
                    ),
                });
                false
            }
            ExportLookup::Ambiguous(origins) => {
                let origins = origins
                    .iter()
                    .map(|origin| origin.module.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                self.diagnostics.push(ProjectDiagnostic {
                    path: from.path.clone(),
                    diagnostic: Diagnostic::error_with_code(
                        span,
                        "ambiguous-export",
                        format!(
                            "`{member}` is exported by multiple star exports from `{}`: {origins}",
                            target_path.display()
                        ),
                    ),
                });
                false
            }
            ExportLookup::Missing => {
                self.diagnostics.push(ProjectDiagnostic {
                    path: from.path.clone(),
                    diagnostic: Diagnostic::error_with_code(
                        span,
                        "module-export-missing",
                        format!(
                            "module `{}` does not export `{member}` for namespace import `{local}`",
                            target_path.display()
                        ),
                    ),
                });
                false
            }
        }
    }

    pub(super) fn check_namespace_path(
        &mut self,
        from: &ProjectModule,
        binding: &NamespaceImportBinding,
        local: &str,
        path: &[String],
        type_only: bool,
        span: Span,
    ) -> bool {
        if path.is_empty() {
            return false;
        }
        let mut target = binding.target;
        for (index, member) in path.iter().enumerate() {
            let current = NamespaceImportBinding {
                target,
                has_value: binding.has_value,
            };
            if !self.check_namespace_member(from, &current, local, member, type_only, span) {
                return false;
            }
            if index + 1 == path.len() {
                return true;
            }
            let Some(reexport) = self.modules[target]
                .index
                .namespace_reexports
                .iter()
                .find(|reexport| reexport.exported == *member)
                .cloned()
            else {
                return false;
            };
            let Some(next) =
                self.resolve_source(&self.modules[target], &reexport.source, reexport.span)
            else {
                return false;
            };
            target = next;
        }
        false
    }

    pub(super) fn namespace_receiver_is_module(
        &mut self,
        binding: &NamespaceImportBinding,
        path: &[String],
    ) -> bool {
        let mut target = binding.target;
        for member in path {
            let Some(reexport) = self.modules[target]
                .index
                .namespace_reexports
                .iter()
                .find(|reexport| reexport.exported == *member)
                .cloned()
            else {
                return false;
            };
            let Some(next) =
                self.resolve_source(&self.modules[target], &reexport.source, reexport.span)
            else {
                return false;
            };
            target = next;
        }
        true
    }

    pub(super) fn visit_statements(
        &mut self,
        module: &ProjectModule,
        statements: &[Statement],
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        self.static_paths.push_scope(statements);
        for statement in statements {
            self.visit_statement(module, statement, bindings);
        }
        self.static_paths.pop_scope();
    }

    pub(super) fn visit_statement(
        &mut self,
        module: &ProjectModule,
        statement: &Statement,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        match &statement.kind {
            StatementKind::Import(_)
            | StatementKind::Empty
            | StatementKind::Break(_)
            | StatementKind::Continue(_) => {}
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => {
                    self.visit_statement(module, declaration, bindings);
                }
                ExportKind::DefaultExpression(expression) => {
                    self.visit_expression(module, expression, bindings, false);
                }
                ExportKind::Named { .. } | ExportKind::All { .. } => {}
            },
            StatementKind::Function(function) => {
                self.visit_annotations(module, &function.annotations, bindings);
                self.visit_type_parameters(module, &function.type_parameters, bindings);
                self.static_paths
                    .push_shadow_scope(parameter_names(&function.parameters));
                self.visit_parameters(module, &function.parameters, bindings);
                if let Some(return_type) = &function.return_type {
                    self.visit_type_node(module, return_type, bindings);
                }
                self.visit_block(module, &function.body, bindings);
                self.static_paths.pop_scope();
            }
            StatementKind::Class(class) => {
                self.visit_annotations(module, &class.annotations, bindings);
                self.visit_type_parameters(module, &class.type_parameters, bindings);
                if let Some(heritage) = &class.extends {
                    match heritage {
                        ClassHeritage::Type(type_node) => {
                            self.visit_type_node(module, type_node, bindings);
                        }
                        ClassHeritage::Expression(expression) => {
                            self.visit_expression(module, expression, bindings, false);
                        }
                    }
                }
                for type_node in &class.implements {
                    self.visit_type_node(module, type_node, bindings);
                }
                for member in &class.members {
                    self.visit_class_member(module, member, bindings);
                }
            }
            StatementKind::Enum(enum_declaration) => {
                self.visit_annotations(module, &enum_declaration.annotations, bindings);
                self.visit_type_parameters(module, &enum_declaration.type_parameters, bindings);
                for member in &enum_declaration.members {
                    if let Some(initializer) = &member.initializer {
                        self.visit_expression(module, initializer, bindings, false);
                    }
                    for field in member.fields.iter().flatten() {
                        self.visit_type_node(module, &field.type_node, bindings);
                    }
                }
            }
            StatementKind::Interface(interface) => {
                self.visit_annotations(module, &interface.annotations, bindings);
                self.visit_type_parameters(module, &interface.type_parameters, bindings);
                for parent in &interface.extends {
                    self.visit_type_node(module, parent, bindings);
                }
                for member in &interface.members {
                    self.visit_interface_member(module, member, bindings);
                }
            }
            StatementKind::TypeAlias(type_alias) => {
                self.visit_annotations(module, &type_alias.annotations, bindings);
                self.visit_type_parameters(module, &type_alias.type_parameters, bindings);
                if let Some(return_type) = &type_alias.return_type {
                    self.visit_type_node(module, return_type, bindings);
                }
                match &type_alias.body {
                    TypeAliasBody::Alias(type_node) => {
                        self.visit_type_node(module, type_node, bindings);
                    }
                    TypeAliasBody::Computation(block) => {
                        self.visit_type_computation(module, block, bindings);
                    }
                }
            }
            StatementKind::Namespace(namespace) => {
                self.visit_annotations(module, &namespace.annotations, bindings);
                let mut index = ModuleIndex::default();
                let merged_namespaces = adjacent_exported_namespace_origins(&namespace.body);
                for statement in &namespace.body {
                    match &statement.kind {
                        StatementKind::Export(export) => index_export(
                            &mut index,
                            export,
                            &module.path,
                            merged_namespaces.get(&statement.span).copied(),
                        ),
                        StatementKind::Import(import) => index.imports.push(import.clone()),
                        _ => {}
                    }
                }
                resolve_pending_local_reexports(&mut index, &module.path);
                self.check_reexports(module, &index);
                self.collect_static_dependencies(module, &index);
                self.visit_statements(module, &namespace.body, bindings);
            }
            StatementKind::Annotation(annotation) => {
                self.visit_annotations(module, &annotation.annotations, bindings);
                if let Some(constructor) = &annotation.constructor {
                    self.visit_parameters(module, &constructor.parameters, bindings);
                    self.visit_block(module, &constructor.body, bindings);
                }
            }
            StatementKind::Macro(macro_declaration) => {
                self.visit_annotations(module, &macro_declaration.annotations, bindings);
                self.visit_type_parameters(module, &macro_declaration.type_parameters, bindings);
                self.visit_parameters(module, &macro_declaration.parameters, bindings);
                if let Some(return_type) = &macro_declaration.return_type {
                    self.visit_type_node(module, return_type, bindings);
                }
                self.visit_block(module, &macro_declaration.body, bindings);
            }
            StatementKind::DeclareGlobal(declare_global) => {
                self.visit_statements(module, &declare_global.body, bindings);
            }
            StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    self.visit_binding_pattern(module, &declaration.pattern, bindings);
                    if let Some(type_node) = &declaration.type_node {
                        self.visit_type_node(module, type_node, bindings);
                    }
                    if let Some(initializer) = &declaration.initializer {
                        self.visit_expression(module, initializer, bindings, false);
                    }
                }
            }
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    self.visit_expression(module, argument, bindings, false);
                }
            }
            StatementKind::If(if_statement) => {
                self.visit_expression(module, &if_statement.condition, bindings, false);
                self.visit_statement(module, &if_statement.then_branch, bindings);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.visit_statement(module, else_branch, bindings);
                }
            }
            StatementKind::While(while_statement) => {
                self.visit_expression(module, &while_statement.condition, bindings, false);
                self.visit_statement(module, &while_statement.body, bindings);
            }
            StatementKind::DoWhile(do_while) => {
                self.visit_statement(module, &do_while.body, bindings);
                self.visit_expression(module, &do_while.condition, bindings, false);
            }
            StatementKind::For(for_statement) => {
                self.static_paths
                    .push_for_scope(for_statement.initializer.as_ref());
                if let Some(initializer) = &for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => {
                            self.visit_statement(
                                module,
                                &Statement {
                                    span: variable.span,
                                    kind: StatementKind::Variable(variable.clone()),
                                },
                                bindings,
                            );
                        }
                        ForInitializer::Expression(expression) => {
                            self.visit_expression(module, expression, bindings, false);
                        }
                    }
                }
                if let Some(condition) = &for_statement.condition {
                    self.visit_expression(module, condition, bindings, false);
                }
                if let Some(update) = &for_statement.update {
                    self.visit_expression(module, update, bindings, false);
                }
                self.visit_statement(module, &for_statement.body, bindings);
                self.static_paths.pop_scope();
            }
            StatementKind::ForIn(for_in) => {
                self.static_paths.push_iteration_scope(&for_in.binding);
                self.visit_for_each_binding(module, &for_in.binding, bindings);
                self.visit_expression(module, &for_in.expression, bindings, false);
                self.visit_statement(module, &for_in.body, bindings);
                self.static_paths.pop_scope();
            }
            StatementKind::ForOf(for_of) => {
                self.static_paths.push_iteration_scope(&for_of.binding);
                self.visit_for_each_binding(module, &for_of.binding, bindings);
                self.visit_expression(module, &for_of.expression, bindings, false);
                self.visit_statement(module, &for_of.body, bindings);
                self.static_paths.pop_scope();
            }
            StatementKind::Try(try_statement) => {
                self.visit_block(module, &try_statement.body, bindings);
                for catch in &try_statement.catch_clauses {
                    self.static_paths.push_catch_scope(catch.parameter.as_ref());
                    if let Some(parameter) = &catch.parameter {
                        if let Some(type_node) = &parameter.type_node {
                            self.visit_type_node(module, type_node, bindings);
                        }
                        if let Some(pattern) = &parameter.pattern {
                            self.visit_pattern(module, pattern, bindings);
                        }
                        if let Some(guard) = &parameter.guard {
                            self.visit_expression(module, guard, bindings, false);
                        }
                    }
                    self.visit_block(module, &catch.body, bindings);
                    self.static_paths.pop_scope();
                }
                if let Some(finally_body) = &try_statement.finally_body {
                    self.visit_block(module, finally_body, bindings);
                }
            }
            StatementKind::Using(using_statement) => {
                for declaration in &using_statement.declarations {
                    if let Some(type_node) = &declaration.type_node {
                        self.visit_type_node(module, type_node, bindings);
                    }
                    self.visit_expression(module, &declaration.initializer, bindings, false);
                }
            }
            StatementKind::Block(block) => self.visit_block(module, block, bindings),
            StatementKind::Expression(expression) => {
                self.visit_expression(module, &expression.expression, bindings, false);
            }
        }
    }

    pub(super) fn visit_for_each_binding(
        &mut self,
        module: &ProjectModule,
        binding: &ForEachBinding,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        match binding {
            ForEachBinding::Variable(variable) => {
                self.visit_statement(
                    module,
                    &Statement {
                        span: variable.span,
                        kind: StatementKind::Variable(variable.clone()),
                    },
                    bindings,
                );
            }
            ForEachBinding::Expression(expression) => {
                self.visit_expression(module, expression, bindings, true);
            }
        }
    }

    pub(super) fn visit_block(
        &mut self,
        module: &ProjectModule,
        block: &BlockStatement,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        self.visit_statements(module, &block.statements, bindings);
    }

    pub(super) fn visit_parameters(
        &mut self,
        module: &ProjectModule,
        parameters: &[Parameter],
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        for parameter in parameters {
            self.visit_annotations(module, &parameter.annotations, bindings);
            self.visit_binding_pattern(module, &parameter.pattern, bindings);
            if let Some(type_node) = &parameter.type_node {
                self.visit_type_node(module, type_node, bindings);
            }
            if let Some(default_value) = &parameter.default_value {
                self.visit_expression(module, default_value, bindings, false);
            }
        }
    }

    pub(super) fn visit_binding_pattern(
        &mut self,
        module: &ProjectModule,
        pattern: &BindingPattern,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        if let BindingPattern::Array(array) = pattern {
            for element in &array.elements {
                match element {
                    ArrayBindingElement::Binding {
                        pattern,
                        default_value,
                        ..
                    } => {
                        self.visit_binding_pattern(module, pattern, bindings);
                        if let Some(default_value) = default_value {
                            self.visit_expression(module, default_value, bindings, false);
                        }
                    }
                    ArrayBindingElement::Rest(rest) => {
                        self.visit_binding_pattern(module, &rest.pattern, bindings);
                    }
                    ArrayBindingElement::Hole(_) => {}
                }
            }
        }
    }

    pub(super) fn visit_annotations(
        &mut self,
        module: &ProjectModule,
        annotations: &[Annotation],
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        for annotation in annotations {
            self.check_namespace_entity_name(module, &annotation.name, bindings, false);
            for argument in &annotation.arguments {
                match argument {
                    AnnotationArgument::Expression(expression) => {
                        self.visit_expression(module, expression, bindings, false);
                    }
                    AnnotationArgument::Type(type_node) => {
                        self.visit_type_node(module, type_node, bindings);
                    }
                    AnnotationArgument::Spread(spread) => {
                        self.visit_expression(module, &spread.argument, bindings, false);
                    }
                }
            }
        }
    }

    pub(super) fn check_namespace_entity_name(
        &mut self,
        module: &ProjectModule,
        name: &EntityName,
        bindings: &HashMap<String, NamespaceImportBinding>,
        type_only: bool,
    ) {
        let Some(first) = name.segments.first() else {
            return;
        };
        let Some(binding) = bindings.get(&first.name) else {
            return;
        };
        if name.segments.len() <= 1 {
            return;
        }
        let path = name
            .segments
            .iter()
            .skip(1)
            .map(|segment| segment.name.clone())
            .collect::<Vec<_>>();
        self.check_namespace_path(module, binding, &first.name, &path, type_only, name.span);
    }

    pub(super) fn visit_type_parameters(
        &mut self,
        module: &ProjectModule,
        parameters: &[TypeParameter],
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        for parameter in parameters {
            if let Some(constraint) = &parameter.constraint {
                self.visit_type_node(module, constraint, bindings);
            }
            if let Some(default) = &parameter.default {
                self.visit_type_node(module, default, bindings);
            }
        }
    }

    pub(super) fn visit_class_member(
        &mut self,
        module: &ProjectModule,
        member: &ClassMember,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        self.visit_annotations(module, &member.annotations, bindings);
        match &member.kind {
            ClassMemberKind::Field(field) => {
                self.visit_member_name(module, &field.name, bindings);
                if let Some(type_node) = &field.type_node {
                    self.visit_type_node(module, type_node, bindings);
                }
                if let Some(initializer) = &field.initializer {
                    self.visit_expression(module, initializer, bindings, false);
                }
            }
            ClassMemberKind::Method(method) => {
                self.visit_member_name(module, &method.name, bindings);
                self.visit_type_parameters(module, &method.type_parameters, bindings);
                self.static_paths
                    .push_shadow_scope(parameter_names(&method.parameters));
                self.visit_parameters(module, &method.parameters, bindings);
                if let Some(return_type) = &method.return_type {
                    self.visit_type_node(module, return_type, bindings);
                }
                self.visit_block(module, &method.body, bindings);
                self.static_paths.pop_scope();
            }
            ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                self.visit_member_name(module, &accessor.name, bindings);
                self.static_paths
                    .push_shadow_scope(parameter_names(&accessor.parameters));
                self.visit_parameters(module, &accessor.parameters, bindings);
                if let Some(return_type) = &accessor.return_type {
                    self.visit_type_node(module, return_type, bindings);
                }
                if let Some(body) = &accessor.body {
                    self.visit_block(module, body, bindings);
                }
                self.static_paths.pop_scope();
            }
            ClassMemberKind::Constructor(constructor) => {
                self.visit_type_parameters(module, &constructor.type_parameters, bindings);
                self.static_paths
                    .push_shadow_scope(parameter_names(&constructor.parameters));
                self.visit_parameters(module, &constructor.parameters, bindings);
                self.visit_block(module, &constructor.body, bindings);
                self.static_paths.pop_scope();
            }
            ClassMemberKind::IndexSignature(signature) => {
                self.visit_type_node(module, &signature.parameter_type, bindings);
                self.visit_type_node(module, &signature.type_node, bindings);
            }
            ClassMemberKind::StaticBlock(block) => {
                self.visit_block(module, &block.body, bindings);
            }
        }
    }

    pub(super) fn visit_interface_member(
        &mut self,
        module: &ProjectModule,
        member: &InterfaceMember,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        self.visit_annotations(module, &member.annotations, bindings);
        match &member.kind {
            InterfaceMemberKind::Field(field) => {
                self.visit_type_node(module, &field.type_node, bindings);
            }
            InterfaceMemberKind::Method(method)
            | InterfaceMemberKind::Getter(method)
            | InterfaceMemberKind::Setter(method) => {
                self.visit_type_parameters(module, &method.type_parameters, bindings);
                self.visit_parameters(module, &method.parameters, bindings);
                if let Some(return_type) = &method.return_type {
                    self.visit_type_node(module, return_type, bindings);
                }
                if let Some(body) = &method.body {
                    self.visit_block(module, body, bindings);
                }
            }
            InterfaceMemberKind::IndexSignature(signature) => {
                self.visit_type_node(module, &signature.parameter_type, bindings);
                self.visit_type_node(module, &signature.type_node, bindings);
            }
            InterfaceMemberKind::CallSignature(signature)
            | InterfaceMemberKind::ConstructSignature(signature) => {
                self.visit_type_parameters(module, &signature.type_parameters, bindings);
                self.visit_parameters(module, &signature.parameters, bindings);
                self.visit_type_node(module, &signature.return_type, bindings);
            }
        }
    }

    pub(super) fn visit_type_computation(
        &mut self,
        module: &ProjectModule,
        computation: &TypeComputationBlock,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        for statement in &computation.statements {
            self.visit_type_computation_statement(module, statement, bindings);
        }
    }

    pub(super) fn visit_type_computation_statement(
        &mut self,
        module: &ProjectModule,
        statement: &TypeComputationStatement,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        match statement {
            TypeComputationStatement::TypeAlias(type_alias) => {
                self.visit_type_parameters(module, &type_alias.type_parameters, bindings);
                if let Some(type_node) = type_alias.alias_type() {
                    self.visit_type_node(module, type_node, bindings);
                }
            }
            TypeComputationStatement::Return(return_type) => {
                self.visit_type_node(module, &return_type.type_node, bindings);
            }
            TypeComputationStatement::If(if_statement) => {
                self.visit_type_node(module, &if_statement.condition, bindings);
                self.visit_type_computation(module, &if_statement.then_branch, bindings);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.visit_type_computation_statement(module, else_branch, bindings);
                }
            }
            TypeComputationStatement::Block(block) => {
                self.visit_type_computation(module, block, bindings);
            }
        }
    }

    pub(super) fn visit_member_name(
        &mut self,
        module: &ProjectModule,
        name: &MemberName,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        if let MemberName::Computed(expression) = name {
            self.visit_expression(module, expression, bindings, false);
        }
    }

    pub(super) fn visit_pattern(
        &mut self,
        module: &ProjectModule,
        pattern: &Pattern,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        match &pattern.kind {
            PatternKind::Type { type_node, .. } => {
                self.visit_type_node(module, type_node, bindings);
            }
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    self.visit_pattern(module, pattern, bindings);
                }
            }
            PatternKind::Array(array) => {
                for pattern in &array.elements {
                    self.visit_pattern(module, pattern, bindings);
                }
            }
            PatternKind::Enum { name, payload, .. } => {
                self.check_namespace_entity_name(module, name, bindings, false);
                if let Some(payload) = payload {
                    for pattern in payload {
                        self.visit_pattern(module, pattern, bindings);
                    }
                }
            }
            PatternKind::Rest(inner) => self.visit_pattern(module, inner, bindings),
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Binding(_)
            | PatternKind::Literal(_)
            | PatternKind::FloatConstant(_) => {}
        }
    }

    pub(super) fn visit_type_node(
        &mut self,
        module: &ProjectModule,
        type_node: &TypeNode,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        match &type_node.kind {
            TypeNodeKind::Named { arguments, .. } => {
                for argument in arguments {
                    self.visit_type_node(module, argument, bindings);
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                if let Some(first) = name.segments.first() {
                    if let Some(binding) = bindings.get(&first.name) {
                        let path = name
                            .segments
                            .iter()
                            .skip(1)
                            .map(|segment| segment.name.clone())
                            .collect::<Vec<_>>();
                        self.check_namespace_path(
                            module,
                            binding,
                            &first.name,
                            &path,
                            true,
                            name.span,
                        );
                    }
                }
                for argument in arguments {
                    self.visit_type_node(module, argument, bindings);
                }
            }
            TypeNodeKind::Infer { constraint, .. } => {
                if let Some(constraint) = constraint {
                    self.visit_type_node(module, constraint, bindings);
                }
            }
            TypeNodeKind::TypeQuery(query) => match &query.operand {
                TypeQueryOperand::EntityName(name) => {
                    if let Some(first) = name.segments.first() {
                        if let Some(binding) = bindings.get(&first.name) {
                            if name.segments.len() > 1 {
                                let path = name
                                    .segments
                                    .iter()
                                    .skip(1)
                                    .map(|segment| segment.name.clone())
                                    .collect::<Vec<_>>();
                                self.check_namespace_path(
                                    module,
                                    binding,
                                    &first.name,
                                    &path,
                                    false,
                                    name.span,
                                );
                            }
                        }
                    }
                }
                TypeQueryOperand::Import(source) => {
                    let target = self.resolve_dependency(module, &source.value, source.span);
                    self.record_static_dependency(
                        module,
                        &source.value,
                        source.span,
                        ModuleDependencyKind::TypeQuery,
                        target,
                    );
                }
            },
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => {
                self.visit_type_node(module, inner, bindings);
            }
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.visit_type_node(module, object_type, bindings);
                self.visit_type_node(module, index_type, bindings);
            }
            TypeNodeKind::Tuple(elements)
            | TypeNodeKind::Union(elements)
            | TypeNodeKind::Intersection(elements) => {
                for element in elements {
                    self.visit_type_node(module, element, bindings);
                }
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => {
                self.visit_type_node(module, type_node, bindings);
            }
            TypeNodeKind::Function(function) => {
                self.visit_type_parameters(module, &function.type_parameters, bindings);
                for parameter in &function.parameters {
                    self.visit_type_node(module, &parameter.type_node, bindings);
                }
                self.visit_type_node(module, &function.type_node, bindings);
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                self.visit_type_node(module, check_type, bindings);
                self.visit_type_node(module, extends_type, bindings);
                self.visit_type_node(module, true_type, bindings);
                self.visit_type_node(module, false_type, bindings);
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.visit_type_node(module, left, bindings);
                self.visit_type_node(module, right, bindings);
            }
            TypeNodeKind::Object(object) => {
                for member in &object.members {
                    self.visit_type_member(module, member, bindings);
                }
            }
            TypeNodeKind::Mapped(mapped) => {
                self.visit_type_node(module, &mapped.constraint, bindings);
                if let Some(name_type) = &mapped.name_type {
                    self.visit_type_node(module, name_type, bindings);
                }
                self.visit_type_node(module, &mapped.value_type, bindings);
            }
            TypeNodeKind::TemplateLiteral(template) => {
                for type_node in &template.types {
                    self.visit_type_node(module, type_node, bindings);
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.visit_type_node(module, &match_expression.subject, bindings);
                for arm in &match_expression.arms {
                    self.visit_type_node(module, &arm.pattern, bindings);
                    if let Some(guard) = &arm.guard {
                        self.visit_type_node(module, guard, bindings);
                    }
                    match &arm.body {
                        TypeMatchArmBody::Type(type_node) => {
                            self.visit_type_node(module, type_node, bindings);
                        }
                        TypeMatchArmBody::Block(block) => {
                            self.visit_type_match_block(module, block, bindings);
                        }
                    }
                }
            }
            TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) => {}
        }
    }

    pub(super) fn visit_type_member(
        &mut self,
        module: &ProjectModule,
        member: &TypeMember,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        match &member.kind {
            TypeMemberKind::Property(property) => {
                self.visit_type_node(module, &property.type_node, bindings);
            }
            TypeMemberKind::Method(method)
            | TypeMemberKind::Getter(method)
            | TypeMemberKind::Setter(method) => {
                self.visit_type_parameters(module, &method.type_parameters, bindings);
                for parameter in &method.parameters {
                    self.visit_type_node(module, &parameter.type_node, bindings);
                }
                if let Some(return_type) = &method.return_type {
                    self.visit_type_node(module, return_type, bindings);
                }
            }
            TypeMemberKind::IndexSignature(signature) => {
                self.visit_type_node(module, &signature.parameter_type, bindings);
                self.visit_type_node(module, &signature.type_node, bindings);
            }
            TypeMemberKind::CallSignature(signature)
            | TypeMemberKind::ConstructSignature(signature) => {
                self.visit_type_parameters(module, &signature.type_parameters, bindings);
                for parameter in &signature.parameters {
                    self.visit_type_node(module, &parameter.type_node, bindings);
                }
                self.visit_type_node(module, &signature.type_node, bindings);
            }
        }
    }

    pub(super) fn visit_type_match_block(
        &mut self,
        module: &ProjectModule,
        block: &TypeMatchBlock,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        for statement in &block.statements {
            match statement {
                TypeMatchBlockStatement::Yield { type_node, .. }
                | TypeMatchBlockStatement::Return { type_node, .. }
                | TypeMatchBlockStatement::Expression { type_node, .. } => {
                    self.visit_type_node(module, type_node, bindings);
                }
            }
        }
    }

    pub(super) fn visit_expression(
        &mut self,
        module: &ProjectModule,
        expression: &Expression,
        bindings: &HashMap<String, NamespaceImportBinding>,
        assignment_target: bool,
    ) {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                if let Some(binding) = bindings
                    .get(&identifier.name)
                    .filter(|_| !self.static_paths.shadows_import(&identifier.name))
                {
                    if assignment_target {
                        self.diagnostics.push(ProjectDiagnostic {
                            path: module.path.clone(),
                            diagnostic: Diagnostic::error_with_code(
                                identifier.span,
                                "readonly-assignment",
                                format!(
                                    "cannot assign to read-only module namespace import `{}`",
                                    identifier.name
                                ),
                            ),
                        });
                        return;
                    }
                    if !binding.has_value {
                        self.diagnostics.push(ProjectDiagnostic {
                            path: module.path.clone(),
                            diagnostic: Diagnostic::error_with_code(
                                identifier.span,
                                "module-export-kind",
                                format!(
                                    "namespace import `{}` is type-only and cannot be used as a value",
                                    identifier.name
                                ),
                            ),
                        });
                    }
                }
            }
            ExpressionKind::Member {
                object, property, ..
            } => {
                if let Some((root, path)) = namespace_path(expression, bindings, &self.static_paths)
                {
                    let binding = &bindings[&root];
                    let valid = self.check_namespace_path(
                        module,
                        binding,
                        &root,
                        &path,
                        false,
                        property.span,
                    );
                    if valid && assignment_target {
                        self.diagnostics.push(ProjectDiagnostic {
                            path: module.path.clone(),
                            diagnostic: Diagnostic::error_with_code(
                                property.span,
                                "readonly-assignment",
                                format!("cannot assign to read-only module namespace member `{root}.{}`", path.join(".")),
                            ),
                        });
                    }
                } else {
                    self.visit_expression(module, object, bindings, false);
                }
            }
            ExpressionKind::Index { object, index, .. } => {
                if let Some((root, path)) = namespace_path(expression, bindings, &self.static_paths)
                {
                    let binding = &bindings[&root];
                    let span = index.span;
                    let valid =
                        self.check_namespace_path(module, binding, &root, &path, false, span);
                    if valid && assignment_target {
                        self.diagnostics.push(ProjectDiagnostic {
                            path: module.path.clone(),
                            diagnostic: Diagnostic::error_with_code(
                                span,
                                "readonly-assignment",
                                format!("cannot assign to read-only module namespace member `{root}.{}`", path.join(".")),
                            ),
                        });
                    }
                } else {
                    self.visit_expression(module, object, bindings, false);
                    if assignment_target {
                        if let Some((root, path)) =
                            namespace_path(object, bindings, &self.static_paths)
                        {
                            let binding = &bindings[&root];
                            // Only the receiver must identify a module. Every export is read-only.
                            if self.namespace_receiver_is_module(binding, &path) {
                                self.diagnostics.push(ProjectDiagnostic {
                                    path: module.path.clone(),
                                    diagnostic: Diagnostic::error_with_code(index.span, "readonly-assignment", format!("cannot assign through read-only module namespace `{root}`")),
                                });
                            }
                        }
                    }
                }
                self.visit_expression(module, index, bindings, false);
            }
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            self.visit_expression(module, expression, bindings, assignment_target);
                        }
                        ArrayElement::Spread(spread) => {
                            self.visit_expression(
                                module,
                                &spread.argument,
                                bindings,
                                assignment_target,
                            );
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => {
                self.visit_expression(module, inner, bindings, assignment_target);
            }
            ExpressionKind::Unary { operand, .. } => {
                self.visit_expression(module, operand, bindings, false);
            }
            ExpressionKind::Update { operand, .. } => {
                self.visit_expression(module, operand, bindings, true);
            }
            ExpressionKind::Binary { left, right, .. } => {
                self.visit_expression(module, left, bindings, false);
                self.visit_expression(module, right, bindings, false);
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                self.visit_expression(module, value, bindings, false);
                self.visit_type_node(module, type_node, bindings);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.visit_expression(module, condition, bindings, false);
                self.visit_expression(module, when_true, bindings, false);
                self.visit_expression(module, when_false, bindings, false);
            }
            ExpressionKind::Assignment { target, value, .. } => {
                self.visit_expression(module, target, bindings, true);
                self.visit_expression(module, value, bindings, false);
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                ..
            } => {
                self.visit_expression(module, callee, bindings, false);
                for type_argument in type_arguments {
                    self.visit_type_node(module, type_argument, bindings);
                }
                self.visit_call_arguments(module, arguments, bindings);
                if let Some(closure) = trailing_closure {
                    self.visit_arrow(module, closure, bindings);
                }
            }
            ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                self.visit_expression(module, callee, bindings, false);
                for type_argument in type_arguments {
                    self.visit_type_node(module, type_argument, bindings);
                }
                self.visit_call_arguments(module, arguments, bindings);
                if let Some(closure) = trailing_closure {
                    self.visit_arrow(module, closure, bindings);
                }
            }
            ExpressionKind::Await(inner) => {
                self.visit_expression(module, inner, bindings, false);
            }
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.visit_expression(module, argument, bindings, false);
                }
            }
            ExpressionKind::Arrow(arrow) => {
                self.visit_arrow(module, arrow, bindings);
            }
            ExpressionKind::Function(function) => {
                self.visit_type_parameters(module, &function.type_parameters, bindings);
                self.static_paths
                    .push_shadow_scope(parameter_names(&function.parameters));
                self.visit_parameters(module, &function.parameters, bindings);
                if let Some(return_type) = &function.return_type {
                    self.visit_type_node(module, return_type, bindings);
                }
                self.visit_block(module, &function.body, bindings);
                self.static_paths.pop_scope();
            }
            ExpressionKind::Class(class) => {
                self.visit_type_parameters(module, &class.type_parameters, bindings);
                if let Some(heritage) = &class.extends {
                    match heritage {
                        ClassHeritage::Type(type_node) => {
                            self.visit_type_node(module, type_node, bindings);
                        }
                        ClassHeritage::Expression(expression) => {
                            self.visit_expression(module, expression, bindings, false);
                        }
                    }
                }
                for type_node in &class.implements {
                    self.visit_type_node(module, type_node, bindings);
                }
                for member in &class.members {
                    self.visit_class_member(module, member, bindings);
                }
            }
            ExpressionKind::Import(import) => {
                if let Some(specifier) = self.static_paths.resolve(&import.argument) {
                    let target = self.resolve_dependency(module, &specifier, import.span);
                    self.record_dynamic_dependency(module, &specifier, import.span, target);
                } else {
                    self.diagnostics.push(ProjectDiagnostic {
                        path: module.path.clone(),
                        diagnostic: Diagnostic::error_with_code(
                            import.span,
                            "unsupported-dynamic-import-path",
                            "dynamic import paths must evaluate to a compile-time string",
                        ),
                    });
                    self.visit_expression(module, &import.argument, bindings, false);
                }
            }
            ExpressionKind::As {
                expression,
                type_node,
            } => {
                self.visit_expression(module, expression, bindings, false);
                self.visit_type_node(module, type_node, bindings);
            }
            ExpressionKind::Match(match_expression) => {
                self.visit_expression(module, &match_expression.subject, bindings, false);
                for arm in &match_expression.arms {
                    self.visit_pattern(module, &arm.pattern, bindings);
                    self.static_paths
                        .push_shadow_scope(pattern_names(&arm.pattern));
                    if let Some(guard) = &arm.guard {
                        self.visit_expression(module, guard, bindings, false);
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => {
                            self.visit_expression(module, expression, bindings, false);
                        }
                        MatchArmBody::Block(block) => {
                            self.visit_block(module, block, bindings);
                        }
                    }
                    self.static_paths.pop_scope();
                }
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.visit_expression(module, expression, bindings, false);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    match item {
                        QuoteItem::Syntax(_) => {}
                        QuoteItem::Interpolation(interpolation) => {
                            self.visit_expression(
                                module,
                                &interpolation.expression,
                                bindings,
                                false,
                            );
                        }
                    }
                }
                if let Some(node) = &quote.body.node {
                    match node.as_ref() {
                        QuoteNode::SourceFile(source_file) => {
                            for statement in &source_file.statements {
                                self.visit_statement(module, statement, bindings);
                            }
                        }
                        QuoteNode::Type(type_node) => {
                            self.visit_type_node(module, type_node, bindings);
                        }
                        QuoteNode::Statement(statement) => {
                            self.visit_statement(module, statement, bindings);
                        }
                        QuoteNode::Expression(expression) => {
                            self.visit_expression(module, expression, bindings, false);
                        }
                        QuoteNode::Pattern(pattern) => {
                            self.visit_pattern(module, pattern, bindings);
                        }
                        QuoteNode::Identifier(_) => {}
                        QuoteNode::Annotation(annotation) => {
                            self.visit_annotations(
                                module,
                                std::slice::from_ref(annotation),
                                bindings,
                            );
                        }
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => {
                self.visit_annotations(module, std::slice::from_ref(annotation), bindings);
            }
            ExpressionKind::This
            | ExpressionKind::Super
            | ExpressionKind::IntLiteral(_)
            | ExpressionKind::FloatLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral => {}
        }
    }

    pub(super) fn visit_call_arguments(
        &mut self,
        module: &ProjectModule,
        arguments: &[CallArgument],
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        for argument in arguments {
            match argument {
                CallArgument::Expression(expression) => {
                    self.visit_expression(module, expression, bindings, false);
                }
                CallArgument::Spread(spread) => {
                    self.visit_expression(module, &spread.argument, bindings, false);
                }
            }
        }
    }

    pub(super) fn visit_arrow(
        &mut self,
        module: &ProjectModule,
        arrow: &ArrowFunctionExpression,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        self.visit_type_parameters(module, &arrow.type_parameters, bindings);
        self.static_paths
            .push_shadow_scope(parameter_names(&arrow.parameters));
        self.visit_parameters(module, &arrow.parameters, bindings);
        if let Some(return_type) = &arrow.return_type {
            self.visit_type_node(module, return_type, bindings);
        }
        match &arrow.body {
            ArrowFunctionBody::Block(block) => self.visit_block(module, block, bindings),
            ArrowFunctionBody::Expression(expression) => {
                self.visit_expression(module, expression, bindings, false);
            }
        }
        self.static_paths.pop_scope();
    }

    pub(super) fn resolve_source(
        &mut self,
        module: &ProjectModule,
        specifier: &str,
        span: Span,
    ) -> Option<usize> {
        let target = self.resolve_dependency(module, specifier, span);
        self.target_index(&target)
    }

    pub(super) fn resolve_dependency(
        &mut self,
        module: &ProjectModule,
        specifier: &str,
        span: Span,
    ) -> ModuleDependencyTarget {
        let key = (module.path.clone(), specifier.to_owned(), span);
        if let Some(cached) = self.source_cache.get(&key) {
            return cached.clone();
        }
        if crate::stdlib::is_std_specifier(specifier) {
            let target = ModuleDependencyTarget::StandardLibrary;
            self.source_cache.insert(key, target.clone());
            return target;
        }
        if !is_relative_specifier(specifier) {
            self.diagnostics.push(ProjectDiagnostic {
                path: module.path.clone(),
                diagnostic: Diagnostic::error_with_code(
                    span,
                    "unsupported-bare-module",
                    format!(
                        "bare module specifier `{specifier}` from `{}` requires toolchain module resolution",
                        module.path.display()
                    ),
                ),
            });
            let target = ModuleDependencyTarget::Unresolved;
            self.source_cache.insert(key, target.clone());
            return target;
        }
        let matches = module_candidates(&module.path, specifier)
            .into_iter()
            .filter(|path| {
                self.by_path.contains_key(path) || self.invalid_paths.contains(path.as_path())
            })
            .collect::<Vec<_>>();
        if let [path] = matches.as_slice() {
            let target = ModuleDependencyTarget::Project(path.clone());
            self.source_cache.insert(key, target.clone());
            return target;
        }
        let code = if matches.is_empty() {
            "module-not-found"
        } else {
            "ambiguous-module"
        };
        let message = if matches.is_empty() {
            format!(
                "cannot resolve module `{specifier}` from `{}`",
                module.path.display()
            )
        } else {
            format!(
                "module specifier `{specifier}` from `{}` matches multiple project files",
                module.path.display()
            )
        };
        self.diagnostics.push(ProjectDiagnostic {
            path: module.path.clone(),
            diagnostic: Diagnostic::error_with_code(span, code, message),
        });
        let target = ModuleDependencyTarget::Unresolved;
        self.source_cache.insert(key, target.clone());
        target
    }

    pub(super) fn require_export(
        &mut self,
        from: &ProjectModule,
        target: usize,
        name: &str,
        type_only: bool,
        span: Span,
        subject: &str,
    ) {
        let target_path = self.modules[target].path.clone();
        let type_only = type_only
            || self.exports[target]
                .get(name)
                .is_some_and(|export| export.values.is_empty() && export.allows_plain_type_import);
        match self.lookup_export(target, name, type_only) {
            ExportLookup::Available => {}
            ExportLookup::WrongKind => {
                let expected = if type_only { "type" } else { "value" };
                self.diagnostics.push(ProjectDiagnostic {
                    path: from.path.clone(),
                    diagnostic: Diagnostic::error_with_code(
                        span,
                        "module-export-kind",
                        format!(
                            "`{name}` from `{}` is not exported as a {expected} export for {subject}",
                            target_path.display()
                        ),
                    ),
                });
            }
            ExportLookup::Ambiguous(origins) => {
                let origins = origins
                    .iter()
                    .map(|origin| origin.module.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                self.diagnostics.push(ProjectDiagnostic {
                    path: from.path.clone(),
                    diagnostic: Diagnostic::error_with_code(
                        span,
                        "ambiguous-export",
                        format!(
                            "`{name}` is exported by multiple star exports from `{}`: {origins}",
                            target_path.display()
                        ),
                    ),
                });
            }
            ExportLookup::Missing => {
                self.diagnostics.push(ProjectDiagnostic {
                    path: from.path.clone(),
                    diagnostic: Diagnostic::error_with_code(
                        span,
                        "module-export-missing",
                        format!(
                            "module `{}` does not export `{name}` for {subject}",
                            target_path.display()
                        ),
                    ),
                });
            }
        }
    }

    pub(super) fn lookup_export(
        &self,
        module: usize,
        name: &str,
        type_only: bool,
    ) -> ExportLookup<'_> {
        let Some(candidate) = self.exports[module].get(name) else {
            return ExportLookup::Missing;
        };
        match (if type_only {
            &candidate.types
        } else {
            &candidate.values
        })
        .as_slice()
        {
            [] => ExportLookup::WrongKind,
            [_] => ExportLookup::Available,
            origins => ExportLookup::Ambiguous(origins),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct NamespaceCandidate {
    pub(super) values: Vec<ExportIdentity>,
    pub(super) types: Vec<ExportIdentity>,
    pub(super) allows_plain_type_import: bool,
}

impl NamespaceCandidate {
    pub(super) fn standard(specifier: &str, export: &crate::stdlib::StdExport) -> Self {
        let mut candidate = Self {
            allows_plain_type_import: specifier == "std/operator" && !export.has_value(),
            ..Self::default()
        };
        candidate.add(
            std_export_kinds(export),
            &std_export_identity(specifier, export),
        );
        candidate
    }

    pub(super) fn add(&mut self, kinds: ExportKinds, identity: &ExportIdentity) {
        if kinds.has_value() && !self.values.contains(identity) {
            self.values.push(identity.clone());
        }
        if kinds.has_type() && !self.types.contains(identity) {
            self.types.push(identity.clone());
        }
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.allows_plain_type_import |= other.allows_plain_type_import;
        for identity in other.values {
            if !self.values.contains(&identity) {
                self.values.push(identity);
            }
        }
        for identity in other.types {
            if !self.types.contains(&identity) {
                self.types.push(identity);
            }
        }
    }

    pub(super) fn retain_types(&mut self) {
        self.values.clear();
        self.allows_plain_type_import = false;
    }

    pub(super) fn is_empty(&self) -> bool {
        self.values.is_empty() && self.types.is_empty()
    }
}

pub(super) fn export_is_macro(exports: &BTreeMap<String, NamespaceCandidate>, name: &str) -> bool {
    exports
        .get(name)
        .is_some_and(|candidate| matches!(candidate.values.as_slice(), [origin] if origin.is_macro))
}

pub(super) fn namespace_export_from_candidate(
    name: String,
    candidate: NamespaceCandidate,
) -> ModuleExport {
    let mut kinds = ExportKinds::default();
    if !candidate.values.is_empty() {
        kinds = kinds.merge(ExportKinds::VALUE);
    }
    if !candidate.types.is_empty() {
        kinds = kinds.merge(ExportKinds::TYPE);
    }
    let ambiguous = candidate.values.len() > 1 || candidate.types.len() > 1;
    let mut identities = candidate.values;
    for identity in candidate.types {
        if !identities.contains(&identity) {
            identities.push(identity);
        }
    }
    let mut origins = identities
        .into_iter()
        .map(|identity| ModuleExportOrigin {
            module: identity.module,
            span: identity.span,
        })
        .collect::<Vec<_>>();
    origins.sort_by(|left, right| {
        left.module
            .cmp(&right.module)
            .then(left.span.start.cmp(&right.span.start))
            .then(left.span.end.cmp(&right.span.end))
    });
    ModuleExport {
        name,
        kinds,
        origins,
        ambiguous,
    }
}

pub(super) fn compute_namespace_exports(
    modules: &[ProjectModule],
    by_path: &HashMap<PathBuf, usize>,
) -> Vec<BTreeMap<String, NamespaceCandidate>> {
    module_export_maps(modules.len(), |index, load| {
        let module = &modules[index];
        namespace_exports_for_module(
            &module.index,
            |source| {
                let target = resolve_module_index(&module.path, source, by_path)?;
                Some((target, modules[target].path.as_path()))
            },
            load,
        )
    })
}
