//! Macros: world.

use super::*;

pub(crate) fn build_import_macro_world(
    root: SourceFile,
    root_source: String,
    root_path: Option<&Path>,
    explicit_modules: &[MacroModule],
) -> World {
    let mut loader = ModuleLoader::new(
        root,
        root_source,
        root_path.map(normalized_absolute_path),
        explicit_modules,
    );
    loader.discover();
    let diagnostics = std::mem::take(&mut loader.diagnostics);
    let world = build_world(std::mem::take(&mut loader.modules));
    let mut state = ExpansionState::new();
    state.diagnostics.extend(diagnostics);
    world
}

pub(crate) fn resolve_import_annotation_macro<'a>(
    world: &'a World,
    module: usize,
    annotation: &Annotation,
) -> Option<(MacroReference, &'a MacroDeclaration)> {
    resolve_annotation_macro(world, module, annotation)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_import_macro_value(
    world: &World,
    calling_module: usize,
    reference: MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: MacroNode,
    state: &mut ExpansionState,
) -> MacroResult<MacroValue> {
    let (value, _) = execute_macro(
        world,
        calling_module,
        reference,
        declaration,
        annotation,
        target,
        state,
    )?;
    let source = match &value {
        MacroValue::Array(values) => values
            .snapshot()
            .iter()
            .find(|value| match value {
                MacroValue::String(_) | MacroValue::UnpairedString(_) => true,
                MacroValue::Node(MacroNode::Statement(statement)) => {
                    matches!(statement.kind, StatementKind::Import(_))
                }
                _ => false,
            })
            .cloned(),
        value => Some(value.clone()),
    };
    if matches!(source, Some(MacroValue::UnpairedString(_))) {
        return Err(unpaired_string_error(annotation.span, "an import macro"));
    }
    Ok(value)
}

pub(crate) fn expand_file_with_source(
    source_file: &SourceFile,
    source: &str,
    path: Option<&Path>,
    modules: &[MacroModule],
    target: crate::CompilationTarget,
) -> MacroExpansion {
    expand_loaded_source(
        source_file.clone(),
        source.to_owned(),
        path.map(normalized_absolute_path),
        modules,
        true,
        target,
    )
}

/// Project checking validates the linked expansion graph before expanding
/// individual modules, so dependency errors already have their owning paths.
pub(crate) fn expand_checked_project_module(
    file: &SourceFile,
    source: &str,
    path: Option<&Path>,
    modules: &[MacroModule],
    target: crate::CompilationTarget,
) -> MacroExpansion {
    expand_loaded_source(
        file.clone(),
        source.to_owned(),
        path.map(normalized_absolute_path),
        modules,
        false,
        target,
    )
}

pub(crate) fn expand_project_file(
    source_file: &SourceFile,
    source: &str,
    path: &Path,
    target: crate::CompilationTarget,
) -> MacroExpansion {
    expand_loaded_source(
        source_file.clone(),
        source.to_owned(),
        Some(normalized_absolute_path(path)),
        &[],
        true,
        target,
    )
}

pub(crate) fn expansion_source_files(
    source_file: &SourceFile,
    path: &Path,
) -> Vec<(PathBuf, SourceFile)> {
    let path = normalized_absolute_path(path);
    let mut loader = ModuleLoader::new(source_file.clone(), String::new(), Some(path.clone()), &[]);
    loader.discover();
    loader
        .modules
        .into_iter()
        .filter_map(|module| Some((module.path?, module.source_file)))
        .collect()
}

pub(super) fn expand_loaded_source(
    root: SourceFile,
    root_source: String,
    root_path: Option<PathBuf>,
    explicit_modules: &[MacroModule],
    check_cycles: bool,
    target: crate::CompilationTarget,
) -> MacroExpansion {
    let mut loader = ModuleLoader::new(root, root_source, root_path, explicit_modules);
    loader.discover();
    let diagnostics = std::mem::take(&mut loader.diagnostics);
    let world = build_world(std::mem::take(&mut loader.modules));
    let mut state = ExpansionState::new_with_target(target);
    state.diagnostics.extend(diagnostics);
    if check_cycles {
        state.diagnostics.extend(
            macro_dependency_cycles(&world)
                .into_iter()
                .map(|(_, issue)| issue),
        );
    }
    let root = world.modules[0].source_file.clone();
    let statements = expand_statement_list(&world, 0, root.statements, 0, &mut state);
    state.quote_modules.extend(root.quote_modules);
    MacroExpansion {
        source_file: SourceFile {
            span: root.span,
            statements,
            kind: root.kind,
            ambient_spans: root.ambient_spans,
            quote_modules: state.quote_modules,
        },
        diagnostics: state.diagnostics,
    }
}

pub(super) struct ModuleLoader<'a> {
    pub(super) explicit_modules: &'a [MacroModule],
    pub(super) modules: Vec<LoadedModule>,
    pub(super) loaded_paths: HashMap<PathBuf, usize>,
    pub(super) explicit_specifiers: HashMap<String, usize>,
    pub(super) explicit_imports: HashMap<PathBuf, HashMap<String, usize>>,
    pub(super) suppress_missing_root_edges: bool,
    pub(super) diagnostics: Vec<Diagnostic>,
}

impl<'a> ModuleLoader<'a> {
    pub(super) fn new(
        root: SourceFile,
        root_source: String,
        root_path: Option<PathBuf>,
        explicit_modules: &'a [MacroModule],
    ) -> Self {
        let specifier = root_path
            .as_deref()
            .map(display_path)
            .unwrap_or_else(|| "<root>".to_owned());
        let mut loaded_paths = HashMap::new();
        if let Some(path) = &root_path {
            loaded_paths.insert(path.clone(), 0);
        }
        let modules = vec![LoadedModule {
            specifier,
            report_load_errors: root_path.is_some(),
            path: root_path,
            source: root_source,
            source_file: root,
            resolved_imports: HashMap::new(),
        }];
        let mut loader = Self {
            explicit_modules,
            modules,
            loaded_paths,
            explicit_specifiers: HashMap::new(),
            explicit_imports: HashMap::new(),
            suppress_missing_root_edges: explicit_modules
                .iter()
                .any(|module| module.importer_path.is_some()),
            diagnostics: Vec::new(),
        };
        loader.load_explicit_modules();
        loader
    }

    pub(super) fn load_explicit_modules(&mut self) {
        for module in self.explicit_modules {
            let importer = module
                .importer_path
                .as_deref()
                .map(normalized_absolute_path);
            let resolved_path = module
                .resolved_path
                .as_deref()
                .map(normalized_absolute_path);
            let context_key = importer
                .clone()
                .map(|path| (path, module.specifier.clone()));
            if let Some((importer, specifier)) = &context_key {
                if self
                    .explicit_imports
                    .get(importer)
                    .is_some_and(|imports| imports.contains_key(specifier))
                {
                    self.push_diagnostic(Diagnostic::error_with_code(
                        Span::empty(0),
                        "macro-module-duplicate",
                        format!(
                            "macro module specifier `{}` from `{}` is provided more than once",
                            module.specifier,
                            display_path(importer)
                        ),
                    ));
                    continue;
                }
            } else if self.explicit_specifiers.contains_key(&module.specifier) {
                self.push_diagnostic(Diagnostic::error_with_code(
                    Span::empty(0),
                    "macro-module-duplicate",
                    format!(
                        "macro module specifier `{}` is provided more than once",
                        module.specifier
                    ),
                ));
                continue;
            }
            let index = if let Some(path) = resolved_path.clone() {
                if let Some(index) = self.loaded_paths.get(&path).copied() {
                    index
                } else {
                    let Some(index) = self.load_explicit_module_source(module, Some(path.clone()))
                    else {
                        continue;
                    };
                    self.loaded_paths.insert(path, index);
                    index
                }
            } else {
                let Some(index) = self.load_explicit_module_source(module, None) else {
                    continue;
                };
                index
            };
            if let Some((importer, specifier)) = context_key {
                self.explicit_imports
                    .entry(importer)
                    .or_default()
                    .insert(specifier, index);
            } else {
                self.explicit_specifiers
                    .insert(module.specifier.clone(), index);
            }
        }
    }

    pub(super) fn load_explicit_module_source(
        &mut self,
        module: &MacroModule,
        path: Option<PathBuf>,
    ) -> Option<usize> {
        let parsed = match path.as_deref() {
            Some(path) => crate::parse_syntax_for_path(&module.source, path),
            None => crate::parse_syntax(&module.source),
        };
        let source_file = match parsed {
            Ok(source_file) => source_file,
            Err(errors) => {
                let message = errors
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ");
                self.push_diagnostic(Diagnostic::error_with_code(
                    Span::empty(0),
                    "macro-module-load",
                    format!(
                        "failed to parse macro module `{}`: {message}",
                        module.specifier
                    ),
                ));
                return None;
            }
        };
        let index = self.modules.len();
        self.modules.push(LoadedModule {
            specifier: path
                .as_deref()
                .map(display_path)
                .unwrap_or_else(|| module.specifier.clone()),
            path,
            source: module.source.clone(),
            source_file,
            resolved_imports: HashMap::new(),
            report_load_errors: true,
        });
        Some(index)
    }

    pub(super) fn discover(&mut self) {
        // Link every static edge, including back edges. Ordinary ESM cycles are legal.
        let mut index = 0;
        while index < self.modules.len() {
            for edge in collect_static_module_edges(&self.modules[index].source_file) {
                if is_standard_library_specifier(&edge.specifier) {
                    continue;
                }
                if let Some(target) = self.resolve_edge(index, &edge) {
                    self.modules[index]
                        .resolved_imports
                        .insert(edge.specifier, target);
                }
            }
            index += 1;
        }
    }

    pub(super) fn resolve_edge(
        &mut self,
        module_index: usize,
        edge: &StaticModuleEdge,
    ) -> Option<usize> {
        if let Some(module_path) = &self.modules[module_index].path {
            if let Some(target) = self
                .explicit_imports
                .get(module_path)
                .and_then(|imports| imports.get(&edge.specifier))
                .copied()
            {
                return Some(target);
            }
        }
        if let Some(target) = self.explicit_specifiers.get(&edge.specifier).copied() {
            return Some(target);
        }
        if !is_relative_specifier(&edge.specifier) {
            return None;
        }
        let report_load_errors = self.modules[module_index].report_load_errors;
        let suppress_missing = module_index == 0 && self.suppress_missing_root_edges;
        let Some(module_path) = self.modules[module_index].path.clone() else {
            if report_load_errors && !suppress_missing {
                self.push_diagnostic(Diagnostic::error_with_code(
                    edge.span,
                    "macro-module-unresolved",
                    format!(
                        "cannot resolve macro module `{}` from `{}`; provide the module source or a project path",
                        edge.specifier, self.modules[module_index].specifier
                    ),
                ));
            }
            return None;
        };
        let Some(path) = resolve_relative_module_path(&module_path, &edge.specifier) else {
            if report_load_errors && !suppress_missing {
                self.push_diagnostic(Diagnostic::error_with_code(
                    edge.span,
                    "macro-module-unresolved",
                    format!(
                        "cannot resolve macro module `{}` from `{}`",
                        edge.specifier,
                        display_path(&module_path)
                    ),
                ));
            }
            return None;
        };
        if let Some(target) = self.loaded_paths.get(&path).copied() {
            return Some(target);
        }
        let source = match std::fs::read_to_string(&path) {
            Ok(source) => source,
            Err(error) => {
                if report_load_errors {
                    self.push_diagnostic(Diagnostic::error_with_code(
                        edge.span,
                        "macro-module-load",
                        format!(
                            "failed to read macro module `{}`: {error}",
                            display_path(&path)
                        ),
                    ));
                }
                return None;
            }
        };
        let source_file = match crate::parse_syntax_for_path(&source, &path) {
            Ok(source_file) => source_file,
            Err(errors) => {
                let message = errors
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ");
                if report_load_errors {
                    self.push_diagnostic(Diagnostic::error_with_code(
                        edge.span,
                        "macro-module-load",
                        format!(
                            "failed to parse macro module `{}`: {message}",
                            display_path(&path)
                        ),
                    ));
                }
                return None;
            }
        };
        let target = self.modules.len();
        self.modules.push(LoadedModule {
            specifier: display_path(&path),
            path: Some(path.clone()),
            source,
            source_file,
            resolved_imports: HashMap::new(),
            report_load_errors: true,
        });
        self.loaded_paths.insert(path, target);
        Some(target)
    }

    pub(super) fn push_diagnostic(&mut self, diagnostic: Diagnostic) {
        if !self
            .diagnostics
            .iter()
            .any(|existing| existing == &diagnostic)
        {
            self.diagnostics.push(diagnostic);
        }
    }
}

impl World {
    pub(super) fn class_data(
        &self,
        reference: MacroReference,
    ) -> Option<std::rc::Rc<MacroClassData>> {
        if let Some(data) = self.class_cache.borrow().get(&reference) {
            return Some(data.clone());
        }
        let module = self.modules.get(reference.module)?;
        let declaration = module.classes.get(reference.name)?;
        let base = declaration
            .extends
            .as_ref()
            .and_then(|heritage| self.resolve_heritage_base(reference.module, heritage));
        let data = std::rc::Rc::new(MacroClassData {
            module: reference.module,
            name: declaration.name.name.clone(),
            declaration: declaration.clone(),
            captured: Vec::new(),
            type_parameters: declaration
                .type_parameters
                .iter()
                .map(|parameter| parameter.name.name.clone())
                .collect(),
            statics: std::cell::RefCell::new(HashMap::new()),
            base: std::cell::RefCell::new(base),
            static_state: std::cell::Cell::new(0),
        });
        self.class_cache
            .borrow_mut()
            .insert(reference, data.clone());
        Some(data)
    }

    pub(super) fn enum_data(
        &self,
        reference: MacroReference,
    ) -> Option<std::rc::Rc<MacroEnumData>> {
        if let Some(data) = self.enum_cache.borrow().get(&reference) {
            return Some(data.clone());
        }
        let module = self.modules.get(reference.module)?;
        let declaration = module.enums.get(reference.name)?;
        let is_tagged = declaration
            .members
            .iter()
            .any(|member| member.fields.is_some());
        let data = std::rc::Rc::new(MacroEnumData {
            module: reference.module,
            name: declaration.name.name.clone(),
            declaration: declaration.clone(),
            captured: Vec::new(),
            values: std::cell::RefCell::new(if is_tagged {
                HashMap::new()
            } else {
                constant_enum_values(declaration)
            }),
            is_tagged,
        });
        self.enum_cache.borrow_mut().insert(reference, data.clone());
        Some(data)
    }

    pub(super) fn class_by_name_in_module(
        &self,
        module: usize,
        name: &str,
    ) -> Option<std::rc::Rc<MacroClassData>> {
        let info = self.modules.get(module)?;
        if let Some(&index) = info.class_names.get(name) {
            return self.class_data(MacroReference {
                module,
                name: index,
            });
        }
        if let Some(ImportBinding::Class(reference)) = info.imports.get(name) {
            return self.class_data(*reference);
        }
        None
    }

    pub(super) fn enum_by_name_in_module(
        &self,
        module: usize,
        name: &str,
    ) -> Option<std::rc::Rc<MacroEnumData>> {
        let info = self.modules.get(module)?;
        if let Some(&index) = info.enum_names.get(name) {
            return self.enum_data(MacroReference {
                module,
                name: index,
            });
        }
        if let Some(ImportBinding::Enum(reference)) = info.imports.get(name) {
            return self.enum_data(*reference);
        }
        None
    }

    pub(super) fn resolve_heritage_base(
        &self,
        module: usize,
        heritage: &ClassHeritage,
    ) -> Option<std::rc::Rc<MacroClassData>> {
        match heritage {
            ClassHeritage::Type(type_node) => self.resolve_heritage_type(module, type_node),
            ClassHeritage::Expression(expression) => {
                self.resolve_heritage_expression(module, expression)
            }
        }
    }

    fn resolve_heritage_type(
        &self,
        module: usize,
        type_node: &TypeNode,
    ) -> Option<std::rc::Rc<MacroClassData>> {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => self.class_by_name_in_module(module, &name.name),
            TypeNodeKind::Qualified { name, .. } => {
                let segments = &name.segments;
                if segments.len() == 2 {
                    if let Some(ImportBinding::Namespace(target)) =
                        self.modules.get(module)?.imports.get(&segments[0].name)
                    {
                        if let Some(ImportBinding::Class(reference)) =
                            self.modules[*target].exports.get(&segments[1].name)
                        {
                            return self.class_data(*reference);
                        }
                    }
                }
                segments
                    .last()
                    .and_then(|segment| self.class_by_name_in_module(module, &segment.name))
            }
            TypeNodeKind::Parenthesized(inner) => self.resolve_heritage_type(module, inner),
            _ => None,
        }
    }

    fn resolve_heritage_expression(
        &self,
        module: usize,
        expression: &Expression,
    ) -> Option<std::rc::Rc<MacroClassData>> {
        match &crate::compile_time::strip_parenthesized(expression).kind {
            ExpressionKind::Identifier(identifier) => {
                self.class_by_name_in_module(module, &identifier.name)
            }
            ExpressionKind::Member {
                object, property, ..
            } => {
                let ExpressionKind::Identifier(identifier) =
                    &crate::compile_time::strip_parenthesized(object).kind
                else {
                    return None;
                };
                let ImportBinding::Namespace(target) =
                    self.modules.get(module)?.imports.get(&identifier.name)?
                else {
                    return None;
                };
                match self.modules[*target].exports.get(&property.name)? {
                    ImportBinding::Class(reference) => self.class_data(*reference),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

pub(super) fn build_world(loaded_modules: Vec<LoadedModule>) -> World {
    let graph = loaded_modules
        .iter()
        .map(|module| {
            (
                module
                    .path
                    .as_deref()
                    .unwrap_or_else(|| Path::new(&module.specifier)),
                &module.source_file,
                &module.resolved_imports,
            )
        })
        .collect::<Vec<_>>();
    let bindings = CastBindings::for_modules(&graph);
    let mut modules = loaded_modules
        .into_iter()
        .zip(bindings)
        .map(|(module, types)| ModuleInfo::new(module, types))
        .collect::<Vec<_>>();
    let exports = compute_module_exports(&modules);
    for (index, module) in modules.iter_mut().enumerate() {
        module.exports = exports.get(index).cloned().unwrap_or_default();
        let mut imports = HashMap::new();
        collect_imports(
            &module.source_file.statements,
            &module.resolved_imports,
            &exports,
            &mut imports,
        );
        module.imports = imports;
    }
    World {
        modules,
        class_cache: std::cell::RefCell::new(HashMap::new()),
        enum_cache: std::cell::RefCell::new(HashMap::new()),
    }
}

pub(crate) fn project_macro_cycles(
    files: Vec<(PathBuf, SourceFile)>,
) -> Vec<(PathBuf, Diagnostic)> {
    if !files
        .iter()
        .any(|(_, file)| crate::macro_imports::contains_macro_declaration(&file.statements))
    {
        return Vec::new();
    }
    let by_path: HashMap<_, _> = files
        .iter()
        .enumerate()
        .map(|(i, (path, _))| (path.clone(), i))
        .collect();
    let world = build_world(
        files
            .into_iter()
            .map(|(path, source_file)| {
                let mut resolved_imports = HashMap::new();
                for edge in collect_static_module_edges(&source_file) {
                    if !is_relative_specifier(&edge.specifier) {
                        continue;
                    }
                    let mut matches = crate::project::module_candidates(&path, &edge.specifier)
                        .into_iter()
                        .filter_map(|path| by_path.get(&path));
                    if let (Some(&index), None) = (matches.next(), matches.next()) {
                        resolved_imports.insert(edge.specifier, index);
                    }
                }
                LoadedModule {
                    specifier: display_path(&path),
                    path: Some(path),
                    source: String::new(),
                    source_file,
                    resolved_imports,
                    report_load_errors: false,
                }
            })
            .collect(),
    );
    macro_dependency_cycles(&world)
        .into_iter()
        .map(|(i, diagnostic)| (world.modules[i].path.clone().unwrap(), diagnostic))
        .collect()
}

pub(super) fn macro_required_modules(world: &World, reference: MacroReference) -> BTreeSet<usize> {
    let declaration = &world.modules[reference.module].macros[reference.name];
    let mut required = BTreeSet::from([reference.module]);
    let mut helpers = vec![(reference.module, &declaration.parameters, &declaration.body)];
    let mut visited_helpers = HashSet::new();
    while let Some((module, parameters, body)) = helpers.pop() {
        let info = &world.modules[module];
        for path in callable_value_references(parameters, body) {
            let mut binding = local_declaration_binding(module, info, &path[0])
                .or_else(|| info.imports.get(&path[0]).copied());
            for member in &path[1..] {
                binding = match binding {
                    Some(ImportBinding::Namespace(target)) => {
                        world.modules[target].exports.get(member).copied()
                    }
                    _ => None,
                };
            }
            if let Some(ImportBinding::Function(helper)) = binding {
                if visited_helpers.insert(helper) {
                    required.insert(helper.module);
                    let function = &world.modules[helper.module].functions[helper.name];
                    helpers.push((helper.module, &function.parameters, &function.body));
                }
            }
        }
    }
    required
}

pub(super) fn macro_dependency_cycles(world: &World) -> Vec<(usize, Diagnostic)> {
    if world.modules.len() < 2 || world.modules.iter().all(|module| module.macros.is_empty()) {
        return Vec::new();
    }
    // Each application waits for its own definition and reachable helpers.
    // Other exports of those modules do not participate in its scheduling.
    let mut required = HashMap::new();
    let mut dependencies = vec![BTreeMap::new(); world.modules.len()];
    for (index, module) in world.modules.iter().enumerate() {
        if module.macros.is_empty()
            && !module.imports.values().any(|binding| {
                matches!(
                    binding,
                    ImportBinding::Macro(_) | ImportBinding::Namespace(_)
                )
            })
        {
            continue;
        }
        let mut collect = |annotation: &Annotation| {
            let Some((reference, _)) = resolve_annotation_macro(world, index, annotation) else {
                return;
            };
            for &target in required
                .entry(reference)
                .or_insert_with(|| macro_required_modules(world, reference))
                .iter()
            {
                if target != index || reference.module != index {
                    dependencies[index]
                        .entry(target)
                        .or_insert((reference.module, annotation.span));
                }
            }
        };
        let mut ignore = |_: &mut Identifier, _: bool| {};
        let mut walker = Hygienizer::new(None, HashSet::new(), &mut ignore);
        walker.visit_annotation = Some(&mut collect);
        walker.statement_list(&mut module.source_file.statements.clone(), true);
    }

    fn visit(
        index: usize,
        world: &World,
        dependencies: &[BTreeMap<usize, (usize, Span)>],
        visited: &mut HashSet<usize>,
        stack: &mut Vec<usize>,
        diagnostics: &mut Vec<(usize, Diagnostic)>,
    ) {
        if !visited.insert(index) {
            return;
        }
        stack.push(index);
        for (&target, &(definition, span)) in &dependencies[index] {
            if let Some(start) = stack.iter().position(|&module| module == target) {
                let mut cycle = stack[start..].to_vec();
                if definition != index && definition != target {
                    cycle.push(definition);
                }
                cycle.push(target);
                let names = cycle
                    .iter()
                    .map(|i| world.modules[*i].specifier.as_str())
                    .collect::<Vec<_>>();
                diagnostics.push((
                    index,
                    Diagnostic::error_with_code(
                        span,
                        "macro-import-cycle",
                        format!("macro module import cycle: {}", names.join(" -> ")),
                    ),
                ));
            } else {
                visit(target, world, dependencies, visited, stack, diagnostics);
            }
        }
        stack.pop();
    }
    let mut diagnostics = Vec::new();
    let mut visited = HashSet::new();
    let mut stack = Vec::new();
    for index in 0..world.modules.len() {
        visit(
            index,
            world,
            &dependencies,
            &mut visited,
            &mut stack,
            &mut diagnostics,
        );
    }
    diagnostics
}

impl ModuleInfo {
    pub(super) fn new(module: LoadedModule, types: CastBindings) -> Self {
        let mut macros = Vec::new();
        let mut functions = Vec::new();
        let mut classes = Vec::new();
        let mut enums = Vec::new();
        collect_module_declarations(
            &module.source_file.statements,
            &mut macros,
            &mut functions,
            &mut classes,
            &mut enums,
        );
        if module.source_file.is_standard_library() {
            macros.retain(|declaration| {
                BuiltinMacro::std_declaration(&declaration.name.name).is_none()
            });
        }
        let macro_names = macros
            .iter()
            .enumerate()
            .map(|(index, declaration)| (declaration.name.name.clone(), index))
            .collect();
        let function_names = functions
            .iter()
            .enumerate()
            .map(|(index, declaration)| (declaration.name.name.clone(), index))
            .collect();
        let class_names = classes
            .iter()
            .enumerate()
            .map(|(index, declaration)| (declaration.name.name.clone(), index))
            .collect();
        let enum_names = enums
            .iter()
            .enumerate()
            .map(|(index, declaration)| (declaration.name.name.clone(), index))
            .collect();
        let value_bindings = declared_value_bindings(&module.source_file.statements);
        Self {
            specifier: module.specifier,
            path: module.path,
            source: module.source,
            source_file: module.source_file,
            macros,
            macro_names,
            functions,
            function_names,
            classes,
            class_names,
            enums,
            enum_names,
            value_bindings,
            types,
            resolved_imports: module.resolved_imports,
            exports: HashMap::new(),
            imports: HashMap::new(),
        }
    }

    pub(super) fn source_path(&self) -> String {
        self.path
            .as_deref()
            .map(display_path)
            .unwrap_or_else(|| self.specifier.clone())
    }
}

pub(super) fn collect_module_exports(
    module_index: usize,
    module: &ModuleInfo,
) -> HashMap<String, ImportBinding> {
    let mut exports = HashMap::new();
    collect_exports_from_statements(
        module_index,
        module,
        &module.source_file.statements,
        &mut exports,
    );
    exports
}

pub(super) fn compute_module_exports(
    modules: &[ModuleInfo],
) -> Vec<HashMap<String, ImportBinding>> {
    let direct = modules
        .iter()
        .enumerate()
        .map(|(index, module)| collect_module_exports(index, module))
        .collect::<Vec<_>>();
    let mut exports = direct.clone();
    for _ in 0..=modules.len() {
        let mut next = direct.clone();
        for (module, module_exports) in modules.iter().zip(&mut next) {
            let mut star_exports = HashMap::new();
            for statement in &module.source_file.statements {
                let StatementKind::Export(export) = &statement.kind else {
                    continue;
                };
                match &export.kind {
                    ExportKind::Named {
                        is_type_only: false,
                        specifiers,
                        source: Some(source),
                    } => {
                        for specifier in specifiers {
                            if specifier.is_type_only {
                                continue;
                            }
                            let imported = module_export_name(&specifier.local);
                            let exported = specifier
                                .exported
                                .as_ref()
                                .map(module_export_name)
                                .unwrap_or_else(|| imported.clone());
                            if let Some(binding) = resolve_export_binding(
                                &module.resolved_imports,
                                &source.value,
                                &imported,
                                &exports,
                            ) {
                                module_exports.insert(exported, binding);
                            }
                        }
                    }
                    ExportKind::Named {
                        is_type_only: false,
                        specifiers,
                        source: None,
                    } => {
                        for specifier in specifiers {
                            if specifier.is_type_only {
                                continue;
                            }
                            let local = module_export_name(&specifier.local);
                            let exported = specifier
                                .exported
                                .as_ref()
                                .map(module_export_name)
                                .unwrap_or_else(|| local.clone());
                            if module_exports.contains_key(&exported) {
                                continue;
                            }
                            let Some(binding) =
                                resolve_local_import_binding(module, &local, &exports)
                            else {
                                continue;
                            };
                            module_exports.insert(exported, binding);
                        }
                    }
                    ExportKind::All {
                        is_type_only: false,
                        namespace,
                        source,
                    } => {
                        if let Some(namespace) = namespace {
                            if let Some(binding) =
                                resolve_namespace_binding(&module.resolved_imports, &source.value)
                            {
                                module_exports.insert(module_export_name(namespace), binding);
                            }
                        } else if let Some(standard) = crate::stdlib::module_exports(&source.value)
                        {
                            for export in standard.iter().filter(|export| export.has_value()) {
                                merge_star_binding(
                                    &mut star_exports,
                                    export.name,
                                    standard_value_binding(&source.value, export.name),
                                );
                            }
                        } else if let Some(target) = module.resolved_imports.get(&source.value) {
                            for (name, binding) in &exports[*target] {
                                merge_star_binding(&mut star_exports, name, *binding);
                            }
                        }
                    }
                    _ => {}
                }
            }
            for (name, binding) in star_exports {
                module_exports.entry(name).or_insert(binding);
            }
        }
        if next == exports {
            break;
        }
        exports = next;
    }
    exports
}

pub(super) fn merge_star_binding(
    exports: &mut HashMap<String, ImportBinding>,
    name: &str,
    binding: ImportBinding,
) {
    if name != "default" {
        exports
            .entry(name.to_owned())
            .and_modify(|existing| {
                if *existing != binding {
                    *existing = ImportBinding::Unknown;
                }
            })
            .or_insert(binding);
    }
}

pub(super) fn prelude_binding(name: &str) -> Option<ImportBinding> {
    if name == "Error" {
        return Some(ImportBinding::PreludeClass("Error"));
    }
    if !crate::stdlib::PRELUDE_VALUES.contains(&name) {
        return None;
    }
    let module = crate::project::standard_declaration_module("std")?;
    let crate::project::LinkedValue::Class { canonical, .. } =
        module.exports.get(name)?.value.as_ref()?
    else {
        return None;
    };
    crate::project::std_prelude_class_name(canonical).map(ImportBinding::PreludeClass)
}

pub(super) fn standard_value_binding(source: &str, name: &str) -> ImportBinding {
    match source {
        "std" => match name {
            "EvaluationTarget" | "PlatformTarget" | "ArchitectureTarget" => {
                Some(ImportBinding::StdEnum(match name {
                    "EvaluationTarget" => "EvaluationTarget",
                    "PlatformTarget" => "PlatformTarget",
                    "ArchitectureTarget" => "ArchitectureTarget",
                    _ => unreachable!(),
                }))
            }
            _ => prelude_binding(name),
        },
        "std/ast" => BuiltinFunction::from_ast_name(name)
            .map(ImportBinding::Builtin)
            .or_else(|| {
                AST_ENUM_NAMES
                    .iter()
                    .copied()
                    .find(|candidate| *candidate == name)
                    .map(ImportBinding::StdEnum)
            }),
        "std/operator" => (name == "Ordering").then_some(ImportBinding::StdEnum("Ordering")),
        "std/collections" => match name {
            "Array" => Some(ImportBinding::StdClass("Array")),
            "Map" => Some(ImportBinding::StdClass("Map")),
            "Set" => Some(ImportBinding::StdClass("Set")),
            "Iterator" => Some(ImportBinding::StdClass("Iterator")),
            _ => None,
        },
        "std/math" => super::evaluator::math::function_name(name).map(ImportBinding::StdFunction),
        "std/time" => match name {
            "Date" => Some(ImportBinding::StdClass("Date")),
            "Month" | "Weekday" => Some(ImportBinding::StdEnum(match name {
                "Month" => "Month",
                "Weekday" => "Weekday",
                _ => unreachable!(),
            })),
            _ => None,
        },
        "std/encoding" => match name {
            "JsonValue" | "TextEncoding" => Some(ImportBinding::StdEnum(match name {
                "JsonValue" => "JsonValue",
                "TextEncoding" => "TextEncoding",
                _ => unreachable!(),
            })),
            "Json" => Some(ImportBinding::StdClass("Json")),
            "Base64" => Some(ImportBinding::StdClass("Base64")),
            _ => None,
        },
        "std/async" => match name {
            "Promise" => Some(ImportBinding::StdClass("Promise")),
            "SettleMode" => Some(ImportBinding::StdEnum("SettleMode")),
            "AbortController" => Some(ImportBinding::StdClass("AbortController")),
            "AbortSignal" => Some(ImportBinding::StdClass("AbortSignal")),
            "Timer" => Some(ImportBinding::StdClass("Timer")),
            _ => None,
        },
        "std/process" => match name {
            "Console" => Some(ImportBinding::BuiltinNamespace("Console")),
            "Process" => Some(ImportBinding::BuiltinNamespace("Process")),
            _ => None,
        },
        _ => None,
    }
    .unwrap_or(ImportBinding::Unknown)
}

pub(super) fn standard_export_binding(source: &str, name: &str) -> Option<ImportBinding> {
    crate::stdlib::export_has_value(source, name)?.then(|| standard_value_binding(source, name))
}

pub(super) fn resolve_export_binding(
    resolved_imports: &HashMap<String, usize>,
    source: &str,
    name: &str,
    exports: &[HashMap<String, ImportBinding>],
) -> Option<ImportBinding> {
    if is_standard_library_specifier(source) {
        return standard_export_binding(source, name);
    }
    let target = resolved_imports.get(source)?;
    exports[*target].get(name).copied()
}

pub(super) fn standard_namespace_specifier(source: &str) -> Option<&'static str> {
    match source {
        "std" => Some("std"),
        "std/types" => Some("std/types"),
        "std/operator" => Some("std/operator"),
        "std/collections" => Some("std/collections"),
        "std/async" => Some("std/async"),
        "std/math" => Some("std/math"),
        "std/time" => Some("std/time"),
        "std/encoding" => Some("std/encoding"),
        "std/ast" => Some("std/ast"),
        "std/process" => Some("std/process"),
        _ => None,
    }
}

pub(super) fn resolve_namespace_binding(
    resolved_imports: &HashMap<String, usize>,
    source: &str,
) -> Option<ImportBinding> {
    if let Some(specifier) = standard_namespace_specifier(source) {
        return Some(ImportBinding::StdNamespace(specifier));
    }
    resolved_imports
        .get(source)
        .copied()
        .map(ImportBinding::Namespace)
}

pub(super) fn resolve_local_import_binding(
    module: &ModuleInfo,
    local: &str,
    exports: &[HashMap<String, ImportBinding>],
) -> Option<ImportBinding> {
    for statement in &module.source_file.statements {
        let StatementKind::Import(import) = &statement.kind else {
            continue;
        };
        if import.is_type_only {
            continue;
        }
        let source = &import.source.value;
        if import
            .default_import
            .as_ref()
            .is_some_and(|default_import| default_import.name == local)
        {
            return resolve_export_binding(&module.resolved_imports, source, "default", exports);
        }
        if import
            .namespace_import
            .as_ref()
            .is_some_and(|namespace_import| namespace_import.name == local)
        {
            return resolve_namespace_binding(&module.resolved_imports, source);
        }
        for specifier in &import.named_imports {
            if specifier.is_type_only {
                continue;
            }
            let imported = module_export_name(&specifier.imported);
            let local_name = specifier
                .local
                .as_ref()
                .map_or_else(|| imported.clone(), |local| local.name.clone());
            if local_name == local {
                return resolve_export_binding(
                    &module.resolved_imports,
                    source,
                    &imported,
                    exports,
                );
            }
        }
    }
    None
}

pub(super) fn collect_exports_from_statements(
    module_index: usize,
    module: &ModuleInfo,
    statements: &[Statement],
    exports: &mut HashMap<String, ImportBinding>,
) {
    for statement in statements {
        let StatementKind::Export(export) = &statement.kind else {
            continue;
        };
        match &export.kind {
            ExportKind::Declaration(declaration) => {
                for name in declared_value_bindings(std::slice::from_ref(declaration.as_ref())) {
                    if let Some(binding) = local_declaration_binding(module_index, module, &name) {
                        exports.insert(name, binding);
                    }
                }
            }
            ExportKind::DefaultDeclaration(declaration) => {
                let binding = declaration_name(declaration)
                    .and_then(|name| local_declaration_binding(module_index, module, name))
                    .unwrap_or(ImportBinding::Unknown);
                exports.insert("default".to_owned(), binding);
            }
            ExportKind::DefaultExpression(_) => {
                exports.insert("default".to_owned(), ImportBinding::Unknown);
            }
            ExportKind::Named {
                is_type_only: false,
                specifiers,
                source: None,
            } => {
                for specifier in specifiers {
                    if specifier.is_type_only {
                        continue;
                    }
                    let local = module_export_name(&specifier.local);
                    let exported = specifier
                        .exported
                        .as_ref()
                        .map(module_export_name)
                        .unwrap_or_else(|| local.clone());
                    if let Some(binding) = local_declaration_binding(module_index, module, &local) {
                        exports.insert(exported, binding);
                    }
                }
            }
            _ => {}
        }
    }
}

pub(super) fn local_declaration_binding(
    module_index: usize,
    module: &ModuleInfo,
    name: &str,
) -> Option<ImportBinding> {
    if let Some(index) = module.macro_names.get(name) {
        Some(ImportBinding::Macro(MacroReference {
            module: module_index,
            name: *index,
        }))
    } else if let Some(index) = module.function_names.get(name) {
        Some(ImportBinding::Function(MacroReference {
            module: module_index,
            name: *index,
        }))
    } else if let Some(index) = module.class_names.get(name) {
        Some(ImportBinding::Class(MacroReference {
            module: module_index,
            name: *index,
        }))
    } else if let Some(index) = module.enum_names.get(name) {
        Some(ImportBinding::Enum(MacroReference {
            module: module_index,
            name: *index,
        }))
    } else {
        module
            .value_bindings
            .contains(name)
            .then_some(ImportBinding::Unknown)
    }
}

pub(super) fn collect_module_declarations(
    statements: &[Statement],
    macros: &mut Vec<MacroDeclaration>,
    functions: &mut Vec<FunctionDeclaration>,
    classes: &mut Vec<ClassDeclaration>,
    enums: &mut Vec<EnumDeclaration>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Macro(declaration) => macros.push(declaration.clone()),
            StatementKind::Function(declaration) => functions.push(declaration.clone()),
            StatementKind::Class(declaration) => classes.push(declaration.clone()),
            StatementKind::Enum(declaration) => enums.push(declaration.clone()),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => {
                    collect_module_declarations(
                        std::slice::from_ref(declaration),
                        macros,
                        functions,
                        classes,
                        enums,
                    );
                }
                _ => {}
            },
            _ => {}
        }
    }
}

pub(super) fn collect_imports(
    statements: &[Statement],
    resolved_imports: &HashMap<String, usize>,
    exports: &[HashMap<String, ImportBinding>],
    imports: &mut HashMap<String, ImportBinding>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Import(import) if !import.is_type_only => {
                let specifier = import.source.value.as_str();
                if let Some(default_import) = &import.default_import {
                    let binding =
                        resolve_export_binding(resolved_imports, specifier, "default", exports)
                            .unwrap_or(ImportBinding::Unknown);
                    imports.insert(default_import.name.clone(), binding);
                }
                if let Some(namespace) = &import.namespace_import {
                    let binding = resolve_namespace_binding(resolved_imports, specifier)
                        .unwrap_or(ImportBinding::Unknown);
                    imports.insert(namespace.name.clone(), binding);
                }
                for imported in &import.named_imports {
                    if imported.is_type_only {
                        continue;
                    }
                    let imported_name = module_export_name(&imported.imported);
                    let local = imported
                        .local
                        .as_ref()
                        .map_or_else(|| imported_name.clone(), |local| local.name.clone());
                    let binding = resolve_export_binding(
                        resolved_imports,
                        specifier,
                        &imported_name,
                        exports,
                    )
                    .unwrap_or(ImportBinding::Unknown);
                    imports.insert(local, binding);
                }
            }
            StatementKind::Namespace(namespace) => {
                collect_imports(&namespace.body, resolved_imports, exports, imports);
            }
            _ => {}
        }
    }
}
