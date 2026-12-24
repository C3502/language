//! Project: exports.

use super::*;

/// The declaration selected by the module linker for a compile-time type reference.
#[derive(Clone, Copy, Debug)]
pub(crate) enum EvaluatorTypeOrigin {
    Standard(&'static str),
    Declaration { module: usize, span: Span },
}

pub(crate) fn evaluator_type_exports(
    modules: &[(&Path, &SourceFile, &HashMap<String, usize>)],
) -> Vec<HashMap<String, EvaluatorTypeOrigin>> {
    let paths: HashMap<_, _> = modules
        .iter()
        .enumerate()
        .map(|(i, (path, _, _))| (*path, i))
        .collect();
    let identities: HashMap<_, _> = ["std", "std/types", "std/collections", "std/ast"]
        .into_iter()
        .flat_map(|source| {
            crate::stdlib::module_exports(source)
                .into_iter()
                .flatten()
                .filter_map(move |export| {
                    let name = crate::macros::standard_macro_type_name(source, export.name)?;
                    Some((
                        std_export_identity(source, export),
                        EvaluatorTypeOrigin::Standard(name),
                    ))
                })
        })
        .collect();
    let indices: Vec<_> = modules
        .iter()
        .map(|(path, file, _)| build_module_index(file, path))
        .collect();
    module_export_maps(modules.len(), |index, load| {
        namespace_exports_for_module(
            &indices[index],
            |source| {
                let &target = modules[index].2.get(source)?;
                Some((target, modules[target].0))
            },
            load,
        )
    })
    .into_iter()
    .map(|exports| {
        exports
            .into_iter()
            .filter_map(|(name, candidate)| match candidate.types.as_slice() {
                [origin] => {
                    let ty = identities.get(origin).copied().or_else(|| {
                        Some(EvaluatorTypeOrigin::Declaration {
                            module: *paths.get(origin.module.as_path())?,
                            span: origin.span,
                        })
                    })?;
                    Some((name, ty))
                }
                _ => None,
            })
            .collect()
    })
    .collect()
}

pub(super) fn namespace_exports_for_module<'a>(
    index: &ModuleIndex,
    resolve: impl Fn(&str) -> Option<(usize, &'a Path)>,
    load: &mut dyn FnMut(usize) -> BTreeMap<String, NamespaceCandidate>,
) -> BTreeMap<String, NamespaceCandidate> {
    let mut result = BTreeMap::<String, NamespaceCandidate>::new();

    for (name, entries) in &index.direct {
        let candidate = result.entry(name.clone()).or_default();
        for entry in entries {
            candidate.add(entry.kinds, &entry.identity);
        }
    }

    for reexport in index.reexports.iter().chain(&index.local_reexports) {
        if crate::stdlib::is_std_specifier(&reexport.source) {
            let Some(export) = crate::stdlib::export(&reexport.source, &reexport.imported) else {
                continue;
            };
            let mut candidate = NamespaceCandidate::standard(&reexport.source, &export);
            if reexport.type_only {
                candidate.retain_types();
            }
            if !candidate.is_empty() {
                result
                    .entry(reexport.exported.clone())
                    .or_default()
                    .merge(candidate);
            }
            continue;
        }
        let Some((target_index, _)) = resolve(&reexport.source) else {
            continue;
        };
        let target_exports = load(target_index);
        let Some(mut candidate) = target_exports.get(&reexport.imported).cloned() else {
            continue;
        };
        if reexport.type_only {
            candidate.retain_types();
        }
        if candidate.is_empty() {
            continue;
        }
        result
            .entry(reexport.exported.clone())
            .or_default()
            .merge(candidate);
    }

    for namespace in &index.namespace_reexports {
        let identity = if crate::stdlib::is_std_specifier(&namespace.source) {
            std_namespace_export_identity(&namespace.source)
        } else {
            let Some((_, target)) = resolve(&namespace.source) else {
                continue;
            };
            namespace_export_identity(target)
        };
        let kinds = if namespace.type_only {
            ExportKinds::TYPE
        } else {
            ExportKinds::BOTH
        };
        let mut candidate = NamespaceCandidate::default();
        candidate.add(kinds, &identity);
        result
            .entry(namespace.exported.clone())
            .or_default()
            .merge(candidate);
    }

    let explicit_kinds = result
        .iter()
        .map(|(name, candidate)| {
            (
                name.clone(),
                ExportKinds {
                    value: !candidate.values.is_empty(),
                    ty: !candidate.types.is_empty(),
                },
            )
        })
        .collect::<HashMap<_, _>>();
    for star in &index.star_exports {
        let target_exports = if let Some(exports) = crate::stdlib::module_exports(&star.source) {
            exports
                .iter()
                .map(|export| {
                    (
                        export.name.to_owned(),
                        NamespaceCandidate::standard(&star.source, export),
                    )
                })
                .collect()
        } else {
            let Some((target_index, _)) = resolve(&star.source) else {
                continue;
            };
            load(target_index)
        };
        for (name, mut candidate) in target_exports {
            if name == "default" {
                continue;
            }
            let explicit = explicit_kinds.get(&name).copied().unwrap_or_default();
            if star.type_only {
                candidate.retain_types();
            } else if explicit.has_value() {
                candidate.values.clear();
            }
            if explicit.has_type() {
                candidate.types.clear();
                candidate.allows_plain_type_import = false;
            }
            if candidate.is_empty() {
                continue;
            }
            result.entry(name).or_default().merge(candidate);
        }
    }

    result
}

pub(super) fn resolve_module_index(
    from: &Path,
    specifier: &str,
    by_path: &HashMap<PathBuf, usize>,
) -> Option<usize> {
    let path = resolve_module_path(from, specifier, by_path)?;
    by_path.get(&path).copied()
}

pub(super) fn resolve_module_path(
    from: &Path,
    specifier: &str,
    by_path: &HashMap<PathBuf, usize>,
) -> Option<PathBuf> {
    if !is_relative_specifier(specifier) {
        return None;
    }
    let matches = module_candidates(from, specifier)
        .into_iter()
        .filter(|candidate| by_path.contains_key(candidate))
        .collect::<Vec<_>>();
    let [index] = matches.as_slice() else {
        return None;
    };
    Some(index.clone())
}

pub(super) fn namespace_path(
    expression: &Expression,
    bindings: &HashMap<String, NamespaceImportBinding>,
    strings: &ConstantStrings,
) -> Option<(String, Vec<String>)> {
    match &expression.kind {
        ExpressionKind::Identifier(identifier) => (bindings.contains_key(&identifier.name)
            && !strings.shadows_import(&identifier.name))
        .then(|| (identifier.name.clone(), Vec::new())),
        ExpressionKind::Parenthesized(inner) => namespace_path(inner, bindings, strings),
        ExpressionKind::Member {
            object, property, ..
        } => {
            let (root, mut path) = namespace_path(object, bindings, strings)?;
            path.push(property.name.clone());
            Some((root, path))
        }
        ExpressionKind::Index { object, index, .. } => {
            let (root, mut path) = namespace_path(object, bindings, strings)?;
            path.push(strings.property_key(index)?);
            Some((root, path))
        }
        _ => None,
    }
}

pub(super) fn build_module_index(file: &SourceFile, module_path: &Path) -> ModuleIndex {
    let mut index = ModuleIndex::default();
    let merged_namespaces = adjacent_exported_namespace_origins(&file.statements);
    for statement in &file.statements {
        match &statement.kind {
            StatementKind::Import(import) => index.imports.push(import.clone()),
            StatementKind::Export(export) => index_export(
                &mut index,
                export,
                module_path,
                merged_namespaces.get(&statement.span).copied(),
            ),
            _ => index_local_declaration(&mut index, statement, module_path),
        }
    }
    resolve_pending_local_reexports(&mut index, module_path);
    merge_namespace_declaration_exports(&mut index, file);
    index
}

pub(crate) fn adjacent_exported_namespace_origins(statements: &[Statement]) -> HashMap<Span, Span> {
    let mut origins = HashMap::new();
    let mut first_exports = HashMap::new();
    for statement in statements {
        let (declaration, exported) = match &statement.kind {
            StatementKind::Export(ExportDeclaration {
                kind: ExportKind::Declaration(declaration),
                ..
            }) => (declaration.as_ref(), true),
            _ => (statement, false),
        };
        let root = match &declaration.kind {
            StatementKind::Namespace(namespace) => namespace.name.segments.first(),
            _ => None,
        };
        if let (true, Some(root)) = (exported, root) {
            let origin = *first_exports.entry(root.name.clone()).or_insert(root.span);
            if origin != root.span {
                origins.insert(statement.span, origin);
            }
        }
    }
    origins
}

pub(super) fn resolve_pending_local_reexports(index: &mut ModuleIndex, module_path: &Path) {
    let import_bindings = collect_import_bindings(&index.imports);
    for reexport in std::mem::take(&mut index.pending_local_reexports) {
        if let Some(binding) = import_bindings.get(&reexport.imported) {
            if binding.namespace {
                let type_only = reexport.type_only || binding.type_only;
                index.namespace_reexports.push(NamespaceReexport {
                    source: binding.source.clone(),
                    exported: reexport.exported,
                    span: reexport.span,
                    type_only,
                });
            } else {
                index.local_reexports.push(Reexport {
                    source: binding.source.clone(),
                    imported: binding.imported.clone(),
                    exported: reexport.exported,
                    type_only: reexport.type_only || binding.type_only,
                    span: reexport.span,
                });
            }
            continue;
        }
        let entries = index.direct.entry(reexport.exported).or_default();
        if let Some(local) = index.locals.get(&reexport.imported) {
            let value = local.value.as_ref().filter(|_| !reexport.type_only);
            for (kinds, identity) in [
                (ExportKinds::VALUE, value),
                (ExportKinds::TYPE, local.ty.as_ref()),
            ] {
                if let Some(identity) = identity {
                    entries.push(ExportEntry {
                        kinds,
                        identity: identity.clone(),
                    });
                }
            }
        } else {
            entries.push(ExportEntry {
                kinds: if reexport.type_only {
                    ExportKinds::TYPE
                } else {
                    ExportKinds::BOTH
                },
                identity: ExportIdentity {
                    module: module_path.to_path_buf(),
                    span: reexport.span,
                    is_macro: false,
                },
            });
        }
    }
}

pub(super) fn collect_import_bindings(
    imports: &[ImportDeclaration],
) -> HashMap<String, ImportBinding> {
    let mut bindings = HashMap::new();
    for import in imports {
        if let Some(default_import) = &import.default_import {
            bindings
                .entry(default_import.name.clone())
                .or_insert_with(|| ImportBinding {
                    source: import.source.value.clone(),
                    imported: "default".to_owned(),
                    type_only: import.is_type_only,
                    namespace: false,
                });
        }
        if let Some(namespace_import) = &import.namespace_import {
            bindings
                .entry(namespace_import.name.clone())
                .or_insert_with(|| ImportBinding {
                    source: import.source.value.clone(),
                    imported: "*".to_owned(),
                    type_only: import.is_type_only,
                    namespace: true,
                });
        }
        for specifier in &import.named_imports {
            let imported = module_export_name(&specifier.imported);
            let local = specifier
                .local
                .as_ref()
                .map_or_else(|| imported.clone(), |local| local.name.clone());
            bindings.entry(local).or_insert_with(|| ImportBinding {
                source: import.source.value.clone(),
                imported,
                type_only: import.is_type_only || specifier.is_type_only,
                namespace: false,
            });
        }
    }
    bindings
}

pub(super) fn merge_namespace_declaration_exports(index: &mut ModuleIndex, file: &SourceFile) {
    let mut mergeable_values = HashSet::new();
    let mut namespaces = HashSet::new();
    for statement in &file.statements {
        let declaration = match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => declaration.as_ref(),
                ExportKind::DefaultExpression(_)
                | ExportKind::Named { .. }
                | ExportKind::All { .. } => continue,
            },
            _ => statement,
        };
        match &declaration.kind {
            StatementKind::Class(class) => {
                mergeable_values.insert(class.name.name.clone());
            }
            StatementKind::Function(function) => {
                mergeable_values.insert(function.name.name.clone());
            }
            StatementKind::Enum(enum_declaration) => {
                mergeable_values.insert(enum_declaration.name.name.clone());
            }
            StatementKind::Interface(interface) => {
                mergeable_values.insert(interface.name.name.clone());
            }
            StatementKind::Namespace(namespace) => {
                if let Some(segment) = namespace.name.segments.first() {
                    namespaces.insert(segment.name.clone());
                }
            }
            _ => {}
        }
    }
    for name in mergeable_values.intersection(&namespaces) {
        let Some(entries) = index.direct.get_mut(name) else {
            continue;
        };
        let Some(identity) = entries.first().map(|entry| entry.identity.clone()) else {
            continue;
        };
        for entry in entries {
            entry.identity = identity.clone();
        }
    }
}

pub(super) fn insert_direct(index: &mut ModuleIndex, name: String, entry: ExportEntry) {
    index.direct.entry(name).or_default().push(entry);
}

pub(super) fn index_export(
    index: &mut ModuleIndex,
    export: &ExportDeclaration,
    module_path: &Path,
    namespace_origin: Option<Span>,
) {
    match &export.kind {
        ExportKind::Declaration(declaration) => {
            index_local_declaration(index, declaration, module_path);
            for (name, kinds, span) in declaration_export_names(declaration) {
                insert_direct(
                    index,
                    name,
                    ExportEntry {
                        kinds,
                        identity: ExportIdentity::declaration(
                            module_path,
                            namespace_origin.unwrap_or(span),
                            declaration,
                        ),
                    },
                );
            }
        }
        ExportKind::DefaultDeclaration(declaration) => {
            index_local_declaration(index, declaration, module_path);
            let kinds = declaration_export_names(declaration)
                .into_iter()
                .next()
                .map_or(ExportKinds::BOTH, |(_, kinds, _)| kinds);
            insert_direct(
                index,
                "default".to_owned(),
                ExportEntry {
                    kinds,
                    identity: ExportIdentity::declaration(
                        module_path,
                        declaration.span,
                        declaration,
                    ),
                },
            );
        }
        ExportKind::DefaultExpression(expression) => {
            insert_direct(
                index,
                "default".to_owned(),
                ExportEntry {
                    kinds: ExportKinds::VALUE,
                    identity: ExportIdentity {
                        module: module_path.to_path_buf(),
                        span: expression.span,
                        is_macro: false,
                    },
                },
            );
        }
        ExportKind::Named {
            is_type_only,
            specifiers,
            source,
        } => {
            for specifier in specifiers {
                let exported = specifier
                    .exported
                    .as_ref()
                    .map_or_else(|| module_export_name(&specifier.local), module_export_name);
                let imported = module_export_name(&specifier.local);
                let type_only = *is_type_only || specifier.is_type_only;
                if let Some(source) = source {
                    index.reexports.push(Reexport {
                        source: source.value.clone(),
                        imported,
                        exported,
                        type_only,
                        span: specifier.span,
                    });
                } else {
                    index.pending_local_reexports.push(PendingLocalReexport {
                        imported,
                        exported,
                        type_only,
                        span: specifier.span,
                    });
                }
            }
        }
        ExportKind::All {
            is_type_only,
            namespace,
            source,
        } => {
            if let Some(namespace) = namespace {
                let name = module_export_name(namespace);
                index.namespace_reexports.push(NamespaceReexport {
                    source: source.value.clone(),
                    exported: name,
                    span: source.span,
                    type_only: *is_type_only,
                });
            } else {
                index.star_exports.push(StarExport {
                    source: source.value.clone(),
                    type_only: *is_type_only,
                    span: source.span,
                });
            }
        }
    }
}

pub(super) fn index_local_declaration(
    index: &mut ModuleIndex,
    statement: &Statement,
    module_path: &Path,
) {
    for (name, kinds, span) in declaration_export_names(statement) {
        if name == "default" {
            continue;
        }
        let local = index.locals.entry(name).or_default();
        if kinds.has_value() {
            local
                .value
                .get_or_insert_with(|| ExportIdentity::declaration(module_path, span, statement));
        }
        if kinds.has_type() {
            local
                .ty
                .get_or_insert_with(|| ExportIdentity::declaration(module_path, span, statement));
        }
    }
}

pub(super) fn declaration_export_names(statement: &Statement) -> Vec<(String, ExportKinds, Span)> {
    match &statement.kind {
        StatementKind::Function(function) => vec![(
            function.name.name.clone(),
            ExportKinds::VALUE,
            function.name.span,
        )],
        StatementKind::Class(class) => {
            vec![(class.name.name.clone(), ExportKinds::BOTH, class.name.span)]
        }
        StatementKind::Enum(enum_declaration) => vec![(
            enum_declaration.name.name.clone(),
            if enum_declaration.category().has_value() {
                ExportKinds::BOTH
            } else {
                ExportKinds::TYPE
            },
            enum_declaration.name.span,
        )],
        StatementKind::Interface(interface) => vec![(
            interface.name.name.clone(),
            ExportKinds::TYPE,
            interface.name.span,
        )],
        StatementKind::TypeAlias(type_alias) => vec![(
            type_alias.name.name.clone(),
            ExportKinds::TYPE,
            type_alias.name.span,
        )],
        StatementKind::Namespace(namespace) => namespace
            .name
            .segments
            .first()
            .map(|name| (name.name.clone(), ExportKinds::BOTH, name.span))
            .into_iter()
            .collect(),
        StatementKind::Annotation(annotation) => vec![(
            annotation.name.name.clone(),
            ExportKinds::BOTH,
            annotation.name.span,
        )],
        StatementKind::Macro(macro_declaration) => vec![(
            macro_declaration.name.name.clone(),
            ExportKinds::VALUE,
            macro_declaration.name.span,
        )],
        StatementKind::Variable(variable) => variable
            .declarations
            .iter()
            .flat_map(|declaration| binding_names(&declaration.pattern))
            .map(|(name, span)| (name, ExportKinds::VALUE, span))
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn binding_names(pattern: &BindingPattern) -> Vec<(String, Span)> {
    match pattern {
        BindingPattern::Identifier(identifier) => {
            vec![(identifier.name.clone(), identifier.span)]
        }
        BindingPattern::Array(array) => array
            .elements
            .iter()
            .flat_map(|element| match element {
                ArrayBindingElement::Binding { pattern, .. } => binding_names(pattern),
                ArrayBindingElement::Rest(rest) => binding_names(&rest.pattern),
                ArrayBindingElement::Hole(_) => Vec::new(),
            })
            .collect(),
    }
}

pub(super) fn parameter_names(parameters: &[Parameter]) -> Vec<String> {
    parameters
        .iter()
        .flat_map(|parameter| binding_names(&parameter.pattern))
        .map(|(name, _)| name)
        .collect()
}

pub(super) fn import_is_type_only(import: &ImportDeclaration) -> bool {
    import.is_type_only
        || (import.default_import.is_none()
            && import.namespace_import.is_none()
            && !import.named_imports.is_empty()
            && import
                .named_imports
                .iter()
                .all(|specifier| specifier.is_type_only))
}

pub(super) fn is_relative_specifier(specifier: &str) -> bool {
    specifier.starts_with("./") || specifier.starts_with("../")
}

pub(crate) fn module_candidates(from: &Path, specifier: &str) -> Vec<PathBuf> {
    let base = normalize_path(
        &from
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .join(specifier),
    );
    let mut candidates = vec![base.clone()];
    if base.extension().is_none() {
        candidates.push(base.with_extension("tsp"));
        candidates.push(base.with_extension("d.tsp"));
        candidates.push(base.join("index.tsp"));
        candidates.push(base.join("index.d.tsp"));
    }
    candidates.dedup();
    candidates
}

pub(super) fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push(component);
                }
            }
            Component::RootDir | Component::Prefix(_) | Component::Normal(_) => {
                normalized.push(component);
            }
        }
    }
    normalized
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GlobalMemberShape {
    Field,
    Method,
    Getter,
    Setter,
}

#[derive(Debug, Clone)]
pub(super) struct GlobalMemberRecord {
    pub(super) shape: GlobalMemberShape,
    pub(super) signature: Option<String>,
    pub(super) span: Span,
}

pub(super) fn strongly_connected_module_components(adjacency: &[Vec<usize>]) -> Vec<Vec<usize>> {
    struct State {
        next_index: usize,
        indices: Vec<Option<usize>>,
        lowlinks: Vec<usize>,
        stack: Vec<usize>,
        on_stack: Vec<bool>,
        components: Vec<Vec<usize>>,
    }

    fn visit(module: usize, adjacency: &[Vec<usize>], state: &mut State) {
        let index = state.next_index;
        state.next_index += 1;
        state.indices[module] = Some(index);
        state.lowlinks[module] = index;
        state.stack.push(module);
        state.on_stack[module] = true;

        for &dependency in &adjacency[module] {
            if state.indices[dependency].is_none() {
                visit(dependency, adjacency, state);
                state.lowlinks[module] = state.lowlinks[module].min(state.lowlinks[dependency]);
            } else if state.on_stack[dependency] {
                state.lowlinks[module] = state.lowlinks[module]
                    .min(state.indices[dependency].expect("visited module has an index"));
            }
        }

        if state.lowlinks[module] != index {
            return;
        }
        let mut component = Vec::new();
        loop {
            let member = state
                .stack
                .pop()
                .expect("strongly connected component is nonempty");
            state.on_stack[member] = false;
            component.push(member);
            if member == module {
                break;
            }
        }
        component.sort_unstable();
        state.components.push(component);
    }

    let mut state = State {
        next_index: 0,
        indices: vec![None; adjacency.len()],
        lowlinks: vec![0; adjacency.len()],
        stack: Vec::new(),
        on_stack: vec![false; adjacency.len()],
        components: Vec::new(),
    };
    for module in 0..adjacency.len() {
        if state.indices[module].is_none() {
            visit(module, adjacency, &mut state);
        }
    }
    state.components
}

pub(super) fn module_entries(dependencies: &[Vec<usize>]) -> Vec<usize> {
    fn finish(
        module: usize,
        dependencies: &[Vec<usize>],
        seen: &mut [bool],
        order: &mut Vec<usize>,
    ) {
        if std::mem::replace(&mut seen[module], true) {
            return;
        }
        for &dependency in &dependencies[module] {
            finish(dependency, dependencies, seen, order);
        }
        order.push(module);
    }
    let mut seen = vec![false; dependencies.len()];
    let mut order = Vec::new();
    for module in 0..dependencies.len() {
        finish(module, dependencies, &mut seen, &mut order);
    }

    seen.fill(false);
    let mut roots = Vec::new();
    let mut pending = Vec::new();
    for root in order.into_iter().rev() {
        if seen[root] {
            continue;
        }
        roots.push(root);
        pending.push(root);
        while let Some(module) = pending.pop() {
            if !std::mem::replace(&mut seen[module], true) {
                pending.extend_from_slice(&dependencies[module]);
            }
        }
    }
    roots.sort_unstable();
    roots
}

pub(super) fn collect_global_extensions(
    initialization: &ModuleInitializationAnalyzer<'_>,
    diagnostics: &mut Vec<ProjectDiagnostic>,
) -> (Vec<GlobalInterfaceExtension>, Vec<GlobalExtensionConflict>) {
    let modules = initialization.modules;
    let by_path = initialization.by_path;
    let dependencies = modules
        .iter()
        .map(|module| {
            module
                .static_dependency_paths()
                .chain(module.dynamic_dependency_paths())
                .filter_map(|path| by_path.get(path).copied())
                .collect()
        })
        .collect::<Vec<_>>();
    let entries = module_entries(&dependencies);
    let mut pending = entries.clone();
    let mut visited = HashSet::new();
    while let Some(module) = pending.pop() {
        if visited.insert(module) {
            pending.extend(
                modules[module]
                    .static_dependency_paths()
                    .filter_map(|path| by_path.get(path).copied()),
            );
        }
    }

    let mut extensions = Vec::new();
    let mut conflicts = Vec::new();
    for (module_index, module) in modules.iter().enumerate() {
        if !visited.contains(&module_index) {
            continue;
        }
        extensions.extend(global_interface_declarations(&module.ast).map(|interface| {
            GlobalInterfaceExtension {
                module: module.path.clone(),
                span: interface.span,
                interface: interface.clone(),
            }
        }));
    }
    detect_global_extension_conflicts(&extensions, &mut conflicts, diagnostics);
    initialization.check_extension_initialization(&entries, &extensions, diagnostics);
    (extensions, conflicts)
}

pub(crate) fn global_interface_declarations(
    source_file: &SourceFile,
) -> impl Iterator<Item = &InterfaceDeclaration> {
    source_file
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::DeclareGlobal(declaration) => Some(&declaration.body),
            _ => None,
        })
        .flatten()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Interface(interface) => Some(interface),
            _ => None,
        })
}

pub(super) fn detect_global_extension_conflicts(
    extensions: &[GlobalInterfaceExtension],
    conflicts: &mut Vec<GlobalExtensionConflict>,
    diagnostics: &mut Vec<ProjectDiagnostic>,
) {
    let mut members = HashMap::<(String, String), Vec<(&Path, GlobalMemberRecord)>>::new();
    for extension in extensions {
        for member in &extension.interface.members {
            let Some((name, record)) = global_member_record(member) else {
                continue;
            };
            let records = members
                .entry((extension.interface.name.name.clone(), name.clone()))
                .or_default();
            if let Some((previous_module, previous)) = records
                .iter()
                .find(|(_, previous)| global_members_conflict(previous, &record))
            {
                let message = format!(
                    "global interface extension `{}.{name}` conflicts with an earlier extension in `{}`",
                    extension.interface.name.name,
                    previous_module.display()
                );
                conflicts.push(GlobalExtensionConflict {
                    module: extension.module.clone(),
                    first_module: previous_module.to_path_buf(),
                    interface: extension.interface.name.name.clone(),
                    member: name.clone(),
                    first: previous.span,
                    second: record.span,
                    message: message.clone(),
                });
                diagnostics.push(ProjectDiagnostic {
                    path: extension.module.clone(),
                    diagnostic: Diagnostic::error_with_code(
                        record.span,
                        "global-extension-conflict",
                        message,
                    ),
                });
            }
            records.push((&extension.module, record));
        }
    }
}

pub(super) fn global_members_conflict(
    left: &GlobalMemberRecord,
    right: &GlobalMemberRecord,
) -> bool {
    match (left.shape, right.shape) {
        (GlobalMemberShape::Getter, GlobalMemberShape::Setter)
        | (GlobalMemberShape::Setter, GlobalMemberShape::Getter) => false,
        (GlobalMemberShape::Method, GlobalMemberShape::Method) => left.signature == right.signature,
        (GlobalMemberShape::Getter, GlobalMemberShape::Getter)
        | (GlobalMemberShape::Setter, GlobalMemberShape::Setter)
        | (GlobalMemberShape::Field, GlobalMemberShape::Field) => true,
        (GlobalMemberShape::Field, _)
        | (GlobalMemberShape::Method, _)
        | (GlobalMemberShape::Getter, _)
        | (GlobalMemberShape::Setter, _) => true,
    }
}

pub(super) fn global_member_record(
    member: &InterfaceMember,
) -> Option<(String, GlobalMemberRecord)> {
    match &member.kind {
        InterfaceMemberKind::Field(field) => Some((
            member_name_key(&field.name)?,
            GlobalMemberRecord {
                shape: GlobalMemberShape::Field,
                signature: None,
                span: member.span,
            },
        )),
        InterfaceMemberKind::Method(method) => Some((
            member_name_key(&method.name)?,
            GlobalMemberRecord {
                shape: GlobalMemberShape::Method,
                signature: Some(global_method_signature(method)),
                span: member.span,
            },
        )),
        InterfaceMemberKind::Getter(method) => Some((
            member_name_key(&method.name)?,
            GlobalMemberRecord {
                shape: GlobalMemberShape::Getter,
                signature: None,
                span: member.span,
            },
        )),
        InterfaceMemberKind::Setter(method) => Some((
            member_name_key(&method.name)?,
            GlobalMemberRecord {
                shape: GlobalMemberShape::Setter,
                signature: None,
                span: member.span,
            },
        )),
        InterfaceMemberKind::IndexSignature(_)
        | InterfaceMemberKind::CallSignature(_)
        | InterfaceMemberKind::ConstructSignature(_) => None,
    }
}

pub(super) fn global_method_signature(method: &InterfaceMethodDeclaration) -> String {
    method
        .parameters
        .iter()
        .map(|parameter| {
            format!(
                "{}:{}:{}",
                parameter.optional,
                parameter.is_rest,
                parameter
                    .type_node
                    .as_ref()
                    .map(crate::resolve::type_key)
                    .unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}
