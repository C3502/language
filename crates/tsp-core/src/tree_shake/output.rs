//! Tree shaking: output.

use super::*;

pub(super) fn shake_project(
    entry: &Path,
    modules: &BTreeMap<PathBuf, SourceFile>,
    roots: TreeShakeRoots,
) -> BTreeMap<PathBuf, SourceFile> {
    let resolver = Resolver::new(modules);
    let Some(entry_key) = resolver.resolve_entry(entry) else {
        return BTreeMap::new();
    };
    let mut infos = BTreeMap::new();
    for (path, file) in modules {
        infos.insert(
            path.clone(),
            collect_top_level_info(path.clone(), file.clone(), &resolver),
        );
    }
    let purity = compute_function_purity(&infos);
    compute_side_effects(&mut infos, &purity);

    let mut state = ShakeState::default();
    state.active_modules.insert(entry_key.clone());
    if roots == TreeShakeRoots::EntryExportsAndSideEffects {
        state.all_exports.insert(entry_key.clone());
    }

    loop {
        let before = state.clone();

        // Resolve requested exports and all-export requests.
        for (module, export_name) in state.requested_exports.clone() {
            let Some(info) = infos.get(&module) else {
                continue;
            };
            if let Some(definition) = info.exports.get(&export_name).cloned() {
                match definition {
                    ExportDef::Local(local) => {
                        state.referenced_names.insert((module.clone(), local));
                    }
                    ExportDef::LocalStatement(statement) => {
                        state.active_extra.insert((module.clone(), statement));
                    }
                    ExportDef::DefaultExpr(statement) => {
                        state.active_extra.insert((module.clone(), statement));
                    }
                    ExportDef::ReexportNamed { source, imported } => {
                        if is_compile_time_specifier(&source) {
                            continue;
                        }
                        if let Some(target) = resolver.resolve_specifier(&module, &source) {
                            if infos.contains_key(&target) {
                                state.requested_exports.insert((target.clone(), imported));
                                state.active_modules.insert(target);
                            }
                        }
                    }
                    ExportDef::ReexportNamespace { source } => {
                        if is_compile_time_specifier(&source) {
                            continue;
                        }
                        if let Some(target) = resolver.resolve_specifier(&module, &source) {
                            if infos.contains_key(&target) {
                                state.all_exports.insert(target.clone());
                                state.active_modules.insert(target);
                            }
                        }
                    }
                }
            } else {
                for star in &info.stars {
                    if is_compile_time_specifier(&star.source) {
                        continue;
                    }
                    if let Some(target) = resolver.resolve_specifier(&module, &star.source) {
                        if infos.contains_key(&target) {
                            state
                                .requested_exports
                                .insert((target.clone(), export_name.clone()));
                            state.active_modules.insert(target);
                            state.star_used.insert((module.clone(), star.statement));
                        }
                    }
                }
            }
        }

        for module in state.all_exports.clone() {
            let Some(info) = infos.get(&module) else {
                continue;
            };
            for (_, definition) in info.exports.clone() {
                match definition {
                    ExportDef::Local(local) => {
                        state.referenced_names.insert((module.clone(), local));
                    }
                    ExportDef::LocalStatement(statement) | ExportDef::DefaultExpr(statement) => {
                        state.active_extra.insert((module.clone(), statement));
                    }
                    ExportDef::ReexportNamed { source, imported } => {
                        if is_compile_time_specifier(&source) {
                            continue;
                        }
                        if let Some(target) = resolver.resolve_specifier(&module, &source) {
                            if infos.contains_key(&target) {
                                state.requested_exports.insert((target.clone(), imported));
                                state.active_modules.insert(target);
                            }
                        }
                    }
                    ExportDef::ReexportNamespace { source } => {
                        if is_compile_time_specifier(&source) {
                            continue;
                        }
                        if let Some(target) = resolver.resolve_specifier(&module, &source) {
                            if infos.contains_key(&target) {
                                state.all_exports.insert(target.clone());
                                state.active_modules.insert(target);
                            }
                        }
                    }
                }
            }
            for star in &info.stars {
                if is_compile_time_specifier(&star.source) {
                    continue;
                }
                if let Some(target) = resolver.resolve_specifier(&module, &star.source) {
                    if infos.contains_key(&target) {
                        state.all_exports.insert(target.clone());
                        state.active_modules.insert(target);
                        state.star_used.insert((module.clone(), star.statement));
                    }
                }
            }
        }

        // Propagate module dependency edges for active modules.
        for module in state.active_modules.clone() {
            let Some(info) = infos.get(&module) else {
                continue;
            };
            for (local, binding) in &info.imports {
                let Some(target) = &binding.target else {
                    continue;
                };
                if !infos.contains_key(target) {
                    continue;
                }
                let target_side_effects = infos
                    .get(target)
                    .map(|target_info| target_info.side_effectful)
                    .unwrap_or(false);
                let referenced = state
                    .referenced_names
                    .contains(&(module.clone(), local.clone()));
                let has_member_receivers = state
                    .member_receivers
                    .iter()
                    .any(|(m, r, _)| *m == module && r == local);
                if binding.is_namespace {
                    if referenced {
                        if state.plain_refs.contains(&(module.clone(), local.clone()))
                            || !has_member_receivers
                        {
                            state.all_exports.insert(target.clone());
                        }
                        for (m, r, property) in &state.member_receivers {
                            if *m == module && r == local {
                                state
                                    .requested_exports
                                    .insert((target.clone(), property.clone()));
                            }
                        }
                        state.active_modules.insert(target.clone());
                    }
                } else if referenced {
                    state
                        .requested_exports
                        .insert((target.clone(), binding.imported.clone()));
                    state.active_modules.insert(target.clone());
                }
                if target_side_effects {
                    state.active_modules.insert(target.clone());
                }
            }
            for (_, target) in &info.dependencies {
                if let Some(target) = target {
                    if infos
                        .get(target)
                        .map(|target_info| target_info.side_effectful)
                        .unwrap_or(false)
                    {
                        state.active_modules.insert(target.clone());
                    }
                }
            }
        }

        // Dynamic imports.
        for (module, specifier) in state.dynamic_imports.clone() {
            if !state.active_modules.contains(&module) {
                continue;
            }
            if let Some(target) = resolver.resolve_specifier(&module, &specifier) {
                if infos.contains_key(&target) {
                    state.active_modules.insert(target.clone());
                    state.all_exports.insert(target);
                }
            }
        }
        if state
            .dynamic_import_unknown
            .iter()
            .any(|module| state.active_modules.contains(module))
        {
            for path in infos.keys() {
                state.active_modules.insert(path.clone());
                state.all_exports.insert(path.clone());
            }
        }

        // Scan all active statements.
        for module in state.active_modules.clone() {
            let Some(info) = infos.get(&module) else {
                continue;
            };
            let snapshot = state.clone();
            let active_indices = info
                .file
                .statements
                .iter()
                .enumerate()
                .filter_map(|(index, _)| {
                    if top_statement_active(info, index, &snapshot, &infos, &purity) {
                        Some(index)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            let mut scanner = Scanner::new(info, &infos, &mut state);
            for index in active_indices {
                scanner.scan_statement(&info.file.statements[index]);
            }
        }

        if state == before {
            break;
        }
    }

    build_output(&entry_key, &infos, &state, &resolver, &purity)
}

pub(super) fn side_effect_import(source: &StringLiteral, span: Span) -> Statement {
    Statement {
        span,
        kind: StatementKind::Import(ImportDeclaration {
            span,
            annotations: Vec::new(),
            is_type_only: false,
            default_import: None,
            namespace_import: None,
            named_imports: Vec::new(),
            source: source.clone(),
        }),
    }
}

pub(super) fn exported_specifier_name(specifier: &ExportSpecifier) -> String {
    specifier
        .exported
        .as_ref()
        .map(module_export_name)
        .unwrap_or_else(|| module_export_name(&specifier.local))
}

pub(super) fn import_specifier_local_name(specifier: &ImportSpecifier) -> String {
    specifier
        .local
        .as_ref()
        .map(|identifier| identifier.name.clone())
        .unwrap_or_else(|| module_export_name(&specifier.imported))
}

pub(super) struct OutputCtx<'a> {
    pub(super) info: &'a ModuleInfo,
    pub(super) state: &'a ShakeState,
    pub(super) infos: &'a BTreeMap<PathBuf, ModuleInfo>,
    pub(super) resolver: &'a Resolver,
    pub(super) purity: &'a BTreeMap<(PathBuf, String), bool>,
}

impl<'a> OutputCtx<'a> {
    pub(super) fn path(&self) -> &Path {
        &self.info.path
    }

    pub(super) fn export_requested(&self, name: &str) -> bool {
        self.state.all_exports.contains(&self.info.path)
            || self
                .state
                .requested_exports
                .contains(&(self.info.path.clone(), name.to_owned()))
    }

    pub(super) fn name_referenced(&self, name: &str) -> bool {
        self.state
            .referenced_names
            .contains(&(self.info.path.clone(), name.to_owned()))
    }

    pub(super) fn statement_impure(&self, statement: &Statement) -> bool {
        let mut env = PurityEnv::new(self.info, self.purity);
        !env.stmt_pure(statement)
    }

    pub(super) fn expr_impure(&self, expression: &Expression) -> bool {
        let mut env = PurityEnv::new(self.info, self.purity);
        !env.expr_pure(expression)
    }

    pub(super) fn side_effect_replacement(
        &self,
        source: &StringLiteral,
        span: Span,
        target: Option<&Path>,
    ) -> Option<Statement> {
        if is_compile_time_specifier(&source.value) {
            return None;
        }
        if let Some(target) = target {
            if self.state.active_modules.contains(target)
                && self
                    .infos
                    .get(target)
                    .map(|info| info.side_effectful)
                    .unwrap_or(false)
            {
                return Some(side_effect_import(source, span));
            }
            return None;
        }
        if is_std_specifier(&source.value) {
            None
        } else {
            Some(side_effect_import(source, span))
        }
    }

    pub(super) fn prune_import(&self, import: &ImportDeclaration, span: Span) -> Option<Statement> {
        if !import_has_runtime_bindings(import) || is_compile_time_specifier(&import.source.value) {
            return None;
        }
        let target = self
            .resolver
            .resolve_specifier(self.path(), &import.source.value);
        let target_ok = target
            .as_ref()
            .map(|target| self.state.active_modules.contains(target))
            .unwrap_or(true);
        let local_used = |name: &str| self.name_referenced(name);
        let namespace_used = |name: &str| {
            self.name_referenced(name)
                || self
                    .state
                    .plain_refs
                    .contains(&(self.info.path.clone(), name.to_owned()))
                || self
                    .state
                    .member_receivers
                    .iter()
                    .any(|(module, receiver, _)| *module == self.info.path && receiver == name)
        };
        let default_import = import
            .default_import
            .clone()
            .filter(|identifier| local_used(&identifier.name) && target_ok);
        let namespace_import = import
            .namespace_import
            .clone()
            .filter(|identifier| namespace_used(&identifier.name) && target_ok);
        let named_imports = import
            .named_imports
            .iter()
            .filter(|specifier| {
                !specifier.is_type_only
                    && local_used(&import_specifier_local_name(specifier))
                    && target_ok
            })
            .cloned()
            .collect::<Vec<_>>();
        if default_import.is_some() || namespace_import.is_some() || !named_imports.is_empty() {
            return Some(Statement {
                span,
                kind: StatementKind::Import(ImportDeclaration {
                    span,
                    annotations: import.annotations.clone(),
                    is_type_only: false,
                    default_import,
                    namespace_import,
                    named_imports,
                    source: import.source.clone(),
                }),
            });
        }
        self.side_effect_replacement(&import.source, span, target.as_deref())
    }

    pub(super) fn prune_class(&self, class: &ClassDeclaration) -> ClassDeclaration {
        let mut pruned = class.clone();
        pruned.members = class
            .members
            .iter()
            .filter(|member| {
                class_member_kept(self.info, &class.name.name, member, self.state, self.infos)
            })
            .cloned()
            .collect();
        pruned
    }

    pub(super) fn prune_variable(
        &self,
        top_index: Option<usize>,
        variable: &VariableStatement,
        nested: bool,
        keep_all: bool,
    ) -> Option<VariableStatement> {
        let extra_active = top_index.is_some_and(|index| {
            self.state
                .active_extra
                .contains(&(self.info.path.clone(), index))
        });
        let declarations = variable
            .declarations
            .iter()
            .filter(|declarator| {
                if variable_declarator_impure(self.info, self.purity, declarator) {
                    return true;
                }
                if extra_active || (nested && keep_all) {
                    return true;
                }
                binding_pattern_names(&declarator.pattern)
                    .iter()
                    .any(|name| {
                        self.name_referenced(name)
                            || (nested && self.state.member_names.contains(name))
                    })
            })
            .cloned()
            .collect::<Vec<_>>();
        if declarations.is_empty() {
            None
        } else {
            let mut pruned = variable.clone();
            pruned.declarations = declarations;
            Some(pruned)
        }
    }

    pub(super) fn prune_namespace(
        &self,
        namespace: &NamespaceDeclaration,
        inherited_keep_all: bool,
    ) -> NamespaceDeclaration {
        let name = entity_name_first(&namespace.name).unwrap_or_default();
        let opaque = self
            .state
            .plain_refs
            .contains(&(self.info.path.clone(), name.clone()));
        let keep_all = inherited_keep_all
            || opaque
            || export_requests_local_name(self.info, &name, self.state);
        let body = namespace
            .body
            .iter()
            .filter_map(|statement| self.prune_nested_statement(statement, keep_all))
            .collect::<Vec<_>>();
        let mut pruned = namespace.clone();
        pruned.body = body;
        pruned
    }

    pub(super) fn prune_declare_global(
        &self,
        declare_global: &DeclareGlobalDeclaration,
    ) -> Option<Statement> {
        let mut body = Vec::new();
        for statement in &declare_global.body {
            match &statement.kind {
                StatementKind::Interface(interface) => {
                    let has_runtime_method = interface.members.iter().any(|member| {
                        let name = interface_member_name(&member.kind).unwrap_or_default();
                        match &member.kind {
                            InterfaceMemberKind::Method(method)
                            | InterfaceMemberKind::Getter(method)
                            | InterfaceMemberKind::Setter(method) => {
                                method.body.is_some()
                                    && (self.state.member_names.contains(&name)
                                        || is_protocol_method(&name))
                            }
                            _ => false,
                        }
                    });
                    if !has_runtime_method {
                        continue;
                    }
                    let members = interface
                        .members
                        .iter()
                        .filter(|member| {
                            let name = interface_member_name(&member.kind).unwrap_or_default();
                            match &member.kind {
                                InterfaceMemberKind::Method(method)
                                | InterfaceMemberKind::Getter(method)
                                | InterfaceMemberKind::Setter(method)
                                    if method.body.is_some() =>
                                {
                                    self.state.member_names.contains(&name)
                                        || is_protocol_method(&name)
                                }
                                _ => true,
                            }
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    let mut pruned = interface.clone();
                    pruned.members = members;
                    body.push(Statement {
                        span: statement.span,
                        kind: StatementKind::Interface(pruned),
                    });
                }
                _ => {
                    if self.statement_impure(statement) {
                        body.push(statement.clone());
                    }
                }
            }
        }
        if body.is_empty() {
            None
        } else {
            let mut pruned = declare_global.clone();
            pruned.body = body;
            Some(Statement {
                span: declare_global.span,
                kind: StatementKind::DeclareGlobal(pruned),
            })
        }
    }

    pub(super) fn prune_nested_statement(
        &self,
        statement: &Statement,
        keep_all: bool,
    ) -> Option<Statement> {
        match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) => {
                    let pruned = self.prune_inner_declaration(usize::MAX, inner, true, keep_all)?;
                    Some(Statement {
                        span: statement.span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export.span,
                            kind: ExportKind::Declaration(Box::new(pruned)),
                        }),
                    })
                }
                ExportKind::DefaultDeclaration(inner) => {
                    let pruned = self.prune_inner_declaration(usize::MAX, inner, true, keep_all)?;
                    Some(Statement {
                        span: statement.span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export.span,
                            kind: ExportKind::DefaultDeclaration(Box::new(pruned)),
                        }),
                    })
                }
                ExportKind::DefaultExpression(expression) => {
                    if keep_all || self.expr_impure(expression) {
                        Some(statement.clone())
                    } else {
                        None
                    }
                }
                ExportKind::Named { .. } | ExportKind::All { .. } => {
                    if keep_all {
                        Some(statement.clone())
                    } else {
                        None
                    }
                }
            },
            StatementKind::Namespace(namespace) => {
                let name = entity_name_first(&namespace.name).unwrap_or_default();
                if keep_all
                    || self.state.member_names.contains(&name)
                    || self.name_referenced(&name)
                    || self.statement_impure(statement)
                {
                    Some(Statement {
                        span: statement.span,
                        kind: StatementKind::Namespace(self.prune_namespace(namespace, keep_all)),
                    })
                } else {
                    None
                }
            }
            _ => {
                if keep_all || self.statement_impure(statement) {
                    let inner =
                        self.prune_inner_declaration(usize::MAX, statement, true, keep_all)?;
                    Some(inner)
                } else {
                    let names = declaration_names_in_statement(statement);
                    if names
                        .iter()
                        .any(|name| self.state.member_names.contains(name))
                    {
                        self.prune_inner_declaration(usize::MAX, statement, true, keep_all)
                    } else if self.statement_impure(statement) {
                        Some(statement.clone())
                    } else {
                        None
                    }
                }
            }
        }
    }

    pub(super) fn prune_inner_declaration(
        &self,
        index: usize,
        inner: &Statement,
        nested: bool,
        keep_all: bool,
    ) -> Option<Statement> {
        match &inner.kind {
            StatementKind::Function(function) => {
                if function.name.name.is_empty() {
                    return Some(inner.clone());
                }
                if nested {
                    if keep_all
                        || self.state.member_names.contains(&function.name.name)
                        || self.name_referenced(&function.name.name)
                    {
                        return Some(inner.clone());
                    }
                    return None;
                }
                if selected_function_overloads(
                    self.info,
                    &function.name.name,
                    self.state,
                    self.infos,
                )
                .contains(&index)
                    || export_requests_local_name(self.info, &function.name.name, self.state)
                {
                    Some(inner.clone())
                } else {
                    None
                }
            }
            StatementKind::Class(class) => {
                if nested
                    && !keep_all
                    && !self.state.member_names.contains(&class.name.name)
                    && !self.name_referenced(&class.name.name)
                    && !self.statement_impure(inner)
                {
                    return None;
                }
                Some(Statement {
                    span: inner.span,
                    kind: StatementKind::Class(self.prune_class(class)),
                })
            }
            StatementKind::Enum(enum_declaration) => {
                if nested
                    && !keep_all
                    && !self
                        .state
                        .member_names
                        .contains(&enum_declaration.name.name)
                    && !self.name_referenced(&enum_declaration.name.name)
                    && !self.statement_impure(inner)
                {
                    return None;
                }
                Some(inner.clone())
            }
            StatementKind::Interface(interface) => {
                if nested
                    && !keep_all
                    && !self.state.member_names.contains(&interface.name.name)
                    && !self.name_referenced(&interface.name.name)
                {
                    return None;
                }
                Some(inner.clone())
            }
            StatementKind::TypeAlias(alias) => {
                if nested
                    && !keep_all
                    && !self.state.member_names.contains(&alias.name.name)
                    && !self.name_referenced(&alias.name.name)
                {
                    return None;
                }
                Some(inner.clone())
            }
            StatementKind::Annotation(annotation) => {
                if nested
                    && !keep_all
                    && !self.state.member_names.contains(&annotation.name.name)
                    && !self.name_referenced(&annotation.name.name)
                {
                    return None;
                }
                Some(inner.clone())
            }
            StatementKind::Macro(macro_declaration) => {
                if nested
                    && !keep_all
                    && !self
                        .state
                        .member_names
                        .contains(&macro_declaration.name.name)
                    && !self.name_referenced(&macro_declaration.name.name)
                {
                    return None;
                }
                Some(inner.clone())
            }
            StatementKind::Namespace(namespace) => {
                let name = entity_name_first(&namespace.name).unwrap_or_default();
                if nested
                    && !keep_all
                    && !self.state.member_names.contains(&name)
                    && !self.name_referenced(&name)
                    && !self.statement_impure(inner)
                {
                    return None;
                }
                Some(Statement {
                    span: inner.span,
                    kind: StatementKind::Namespace(self.prune_namespace(namespace, keep_all)),
                })
            }
            StatementKind::DeclareGlobal(declare_global) => {
                self.prune_declare_global(declare_global)
            }
            StatementKind::Variable(variable) => {
                let top_index = if nested { None } else { Some(index) };
                self.prune_variable(top_index, variable, nested, keep_all)
                    .map(|pruned| Statement {
                        span: inner.span,
                        kind: StatementKind::Variable(pruned),
                    })
            }
            _ => {
                if self.statement_impure(inner) || (nested && keep_all) {
                    Some(inner.clone())
                } else {
                    None
                }
            }
        }
    }

    pub(super) fn prune_export(
        &self,
        index: usize,
        export: &ExportDeclaration,
        span: Span,
    ) -> Option<Statement> {
        match &export.kind {
            ExportKind::Declaration(inner) => {
                if !declaration_active(self.info, index, inner, self.state, self.infos, self.purity)
                {
                    return None;
                }
                let pruned = self.prune_inner_declaration(index, inner, false, false)?;
                let requested = declaration_names_in_statement(inner)
                    .iter()
                    .any(|name| self.export_requested(name));
                if requested {
                    Some(Statement {
                        span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export.span,
                            kind: ExportKind::Declaration(Box::new(pruned)),
                        }),
                    })
                } else {
                    Some(pruned)
                }
            }
            ExportKind::DefaultDeclaration(inner) => {
                let requested = self.export_requested("default");
                let impure = self.statement_impure(inner);
                if !requested && !impure {
                    return None;
                }
                let pruned = self.prune_inner_declaration(index, inner, false, false)?;
                if requested {
                    Some(Statement {
                        span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export.span,
                            kind: ExportKind::DefaultDeclaration(Box::new(pruned)),
                        }),
                    })
                } else {
                    Some(pruned)
                }
            }
            ExportKind::DefaultExpression(expression) => {
                if self.export_requested("default") {
                    Some(Statement {
                        span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export.span,
                            kind: ExportKind::DefaultExpression(expression.clone()),
                        }),
                    })
                } else if self.expr_impure(expression) {
                    Some(Statement {
                        span,
                        kind: StatementKind::Expression(ExpressionStatement {
                            span,
                            has_semicolon: true,
                            expression: expression.clone(),
                        }),
                    })
                } else {
                    None
                }
            }
            ExportKind::Named {
                is_type_only,
                specifiers,
                source,
            } => {
                if *is_type_only || !named_export_has_runtime_specifier(specifiers) {
                    return None;
                }
                if let Some(source) = source {
                    let target = self.resolver.resolve_specifier(self.path(), &source.value);
                    let compile_time = is_compile_time_specifier(&source.value);
                    let target_ok = !compile_time
                        && target
                            .as_ref()
                            .map(|target| self.state.active_modules.contains(target))
                            .unwrap_or(true);
                    let kept = specifiers
                        .iter()
                        .filter(|specifier| {
                            !specifier.is_type_only
                                && target_ok
                                && self.export_requested(&exported_specifier_name(specifier))
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    if !kept.is_empty() {
                        Some(Statement {
                            span,
                            kind: StatementKind::Export(ExportDeclaration {
                                span: export.span,
                                kind: ExportKind::Named {
                                    is_type_only: false,
                                    specifiers: kept,
                                    source: Some(source.clone()),
                                },
                            }),
                        })
                    } else {
                        self.side_effect_replacement(source, span, target.as_deref())
                    }
                } else {
                    let kept = specifiers
                        .iter()
                        .filter(|specifier| {
                            !specifier.is_type_only
                                && self.export_requested(&exported_specifier_name(specifier))
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    if kept.is_empty() {
                        None
                    } else {
                        Some(Statement {
                            span,
                            kind: StatementKind::Export(ExportDeclaration {
                                span: export.span,
                                kind: ExportKind::Named {
                                    is_type_only: false,
                                    specifiers: kept,
                                    source: None,
                                },
                            }),
                        })
                    }
                }
            }
            ExportKind::All {
                is_type_only,
                namespace,
                source,
            } => {
                if *is_type_only {
                    return None;
                }
                let target = self.resolver.resolve_specifier(self.path(), &source.value);
                let compile_time = is_compile_time_specifier(&source.value);
                let target_ok = !compile_time
                    && target
                        .as_ref()
                        .map(|target| self.state.active_modules.contains(target))
                        .unwrap_or(true);
                let used = if let Some(namespace) = namespace {
                    self.export_requested(&module_export_name(namespace))
                } else {
                    self.state
                        .star_used
                        .contains(&(self.info.path.clone(), index))
                        || self.state.all_exports.contains(&self.info.path)
                };
                if used && target_ok {
                    Some(Statement {
                        span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export.span,
                            kind: ExportKind::All {
                                is_type_only: false,
                                namespace: namespace.clone(),
                                source: source.clone(),
                            },
                        }),
                    })
                } else {
                    self.side_effect_replacement(source, span, target.as_deref())
                }
            }
        }
    }

    pub(super) fn prune_top_statement(
        &self,
        index: usize,
        statement: &Statement,
    ) -> Option<Statement> {
        let path = self.path();
        match &statement.kind {
            StatementKind::Import(import) => self.prune_import(import, statement.span),
            StatementKind::Export(export) => self.prune_export(index, export, statement.span),
            StatementKind::Function(function) => {
                if function.name.name.is_empty() {
                    if self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                    {
                        Some(statement.clone())
                    } else {
                        None
                    }
                } else if selected_function_overloads(
                    self.info,
                    &function.name.name,
                    self.state,
                    self.infos,
                )
                .contains(&index)
                {
                    Some(statement.clone())
                } else {
                    None
                }
            }
            StatementKind::Class(class) => {
                let active = class.name.name.is_empty()
                    || self.name_referenced(&class.name.name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                    || self.info.stmt_impure.get(index).copied().unwrap_or(false);
                if active {
                    Some(Statement {
                        span: statement.span,
                        kind: StatementKind::Class(self.prune_class(class)),
                    })
                } else {
                    None
                }
            }
            StatementKind::Enum(enum_declaration) => {
                if self.name_referenced(&enum_declaration.name.name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                    || self.info.stmt_impure[index]
                {
                    Some(statement.clone())
                } else {
                    None
                }
            }
            StatementKind::Interface(interface) => {
                if self.name_referenced(&interface.name.name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                {
                    Some(statement.clone())
                } else {
                    None
                }
            }
            StatementKind::TypeAlias(alias) => {
                if self.name_referenced(&alias.name.name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                {
                    Some(statement.clone())
                } else {
                    None
                }
            }
            StatementKind::Annotation(annotation) => {
                if self.name_referenced(&annotation.name.name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                {
                    Some(statement.clone())
                } else {
                    None
                }
            }
            StatementKind::Macro(macro_declaration) => {
                if self.name_referenced(&macro_declaration.name.name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                {
                    Some(statement.clone())
                } else {
                    None
                }
            }
            StatementKind::Namespace(namespace) => {
                let name = entity_name_first(&namespace.name).unwrap_or_default();
                if self.name_referenced(&name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                    || self.info.stmt_impure[index]
                {
                    Some(Statement {
                        span: statement.span,
                        kind: StatementKind::Namespace(self.prune_namespace(namespace, false)),
                    })
                } else {
                    None
                }
            }
            StatementKind::DeclareGlobal(declare_global) => {
                self.prune_declare_global(declare_global)
            }
            StatementKind::Variable(variable) => self
                .prune_variable(Some(index), variable, false, false)
                .map(|pruned| Statement {
                    span: statement.span,
                    kind: StatementKind::Variable(pruned),
                }),
            StatementKind::Empty => None,
            _ => {
                let impure = self
                    .info
                    .stmt_impure
                    .get(index)
                    .copied()
                    .unwrap_or_else(|| self.statement_impure(statement));
                if impure
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                {
                    let _ = path;
                    Some(statement.clone())
                } else {
                    None
                }
            }
        }
    }
}

pub(super) fn build_output(
    entry: &Path,
    infos: &BTreeMap<PathBuf, ModuleInfo>,
    state: &ShakeState,
    resolver: &Resolver,
    purity: &BTreeMap<(PathBuf, String), bool>,
) -> BTreeMap<PathBuf, SourceFile> {
    let mut output = BTreeMap::new();
    for (path, info) in infos {
        if !state.active_modules.contains(path) && path != entry {
            continue;
        }
        let ctx = OutputCtx {
            info,
            state,
            infos,
            resolver,
            purity,
        };
        let statements = info
            .file
            .statements
            .iter()
            .enumerate()
            .filter_map(|(index, statement)| ctx.prune_top_statement(index, statement))
            .collect::<Vec<_>>();
        let mut file = info.file.clone();
        file.statements = statements;
        output.insert(path.clone(), file);
    }
    output
}
