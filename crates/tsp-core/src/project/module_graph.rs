//! Project: module graph.

use super::*;

#[derive(Debug, Clone)]
pub(super) struct NamespaceImportBinding {
    pub(super) target: usize,
    pub(super) has_value: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct ModuleDependencies {
    pub(super) static_dependencies: Vec<ModuleDependency>,
    pub(super) dynamic_dependencies: Vec<ModuleDependency>,
}

pub fn check_modules(sources: &[ProjectSource]) -> Vec<ProjectDiagnostic> {
    check_modules_with_target(sources, CompilationTarget::default())
}

pub fn check_modules_with_target(
    sources: &[ProjectSource],
    target: CompilationTarget,
) -> Vec<ProjectDiagnostic> {
    let graph = build_module_graph_with_target(sources, target);
    let mut diagnostics = graph.diagnostics;
    for failure in graph.parse_failures {
        diagnostics.extend(failure.diagnostics.into_iter().map(|mut diagnostic| {
            if diagnostic.code.is_none() {
                diagnostic.code = Some("parse-error".to_owned());
            }
            ProjectDiagnostic {
                path: failure.path.clone(),
                diagnostic,
            }
        }));
    }
    diagnostics
}

pub fn build_module_graph(sources: &[ProjectSource]) -> ProjectModuleGraph {
    build_module_graph_with_target(sources, CompilationTarget::default())
}

pub fn build_module_graph_with_target(
    sources: &[ProjectSource],
    target: CompilationTarget,
) -> ProjectModuleGraph {
    let crate::macro_imports::ImportMacroPass {
        sources,
        source_files,
        diagnostics: import_macro_diagnostics,
    } = crate::macro_imports::apply_import_macros(sources, target);
    let mut graph = build_module_graph_from_rewritten_sources(&sources, &source_files, target);
    if !import_macro_diagnostics.is_empty() {
        let mut diagnostics = import_macro_diagnostics
            .into_iter()
            .map(|(path, diagnostic)| ProjectDiagnostic { path, diagnostic })
            .collect::<Vec<_>>();
        diagnostics.extend(graph.diagnostics);
        graph.diagnostics = diagnostics;
    }
    graph
}

pub(crate) fn build_module_graph_from_rewritten_sources(
    sources: &[ProjectSource],
    source_files: &[Option<SourceFile>],
    target: CompilationTarget,
) -> ProjectModuleGraph {
    let mut modules = Vec::new();
    let mut by_path = HashMap::new();
    let mut parse_failures = Vec::new();
    let mut files = Vec::new();

    for (source, source_file) in sources.iter().zip(source_files) {
        let file = match source_file {
            Some(file) => file.clone(),
            None => match crate::parse_syntax_for_path(&source.source, &source.path) {
                Ok(file) => file,
                Err(diagnostics) => {
                    parse_failures.push(ProjectParseFailure {
                        path: normalize_path(&source.path),
                        diagnostics,
                    });
                    continue;
                }
            },
        };
        files.push((normalize_path(&source.path), file));
    }
    let linked = build_linked_project_from_asts(&files);
    let mut compile_time_files = Vec::new();
    let mut unavailable = HashMap::new();
    for (path, file) in files {
        let imports = linked.import_bindings(&path, &file);
        let semantics = crate::annotations::AnnotationSemantics::from_source(&file, Some(&imports));
        let filtered = crate::target::filter_source_file_with_semantics(&file, target, &semantics);
        let compile_time_target = CompilationTarget {
            evaluation: crate::target::EvaluationPhase::CompileTime,
            ..target
        };
        let compile_time = crate::target::filter_source_file_with_semantics(
            &file,
            compile_time_target,
            &semantics,
        );
        compile_time_files.push((path.clone(), compile_time.source_file));
        unavailable.insert(path.clone(), compile_time.unavailable_functions);
        let index = build_module_index(&filtered.source_file, &path);
        by_path.insert(path.clone(), modules.len());
        modules.push(ProjectModule {
            path,
            index,
            file: filtered.source_file,
        });
    }

    let mut diagnostics = Vec::new();
    let export_candidates = compute_namespace_exports(&modules, &by_path);
    let compile_time = crate::compile_time::Context::new(
        &compile_time_files,
        build_linked_project_from_asts(&compile_time_files),
        unavailable,
    );
    let mut resolver = ModuleResolver {
        modules: &modules,
        by_path: &by_path,
        invalid_paths: parse_failures
            .iter()
            .map(|failure| failure.path.as_path())
            .collect(),
        diagnostics: &mut diagnostics,
        exports: &export_candidates,
        namespace_imports: HashMap::new(),
        public_namespace_imports: HashMap::new(),
        dependencies: HashMap::new(),
        source_cache: HashMap::new(),
        static_paths: ConstantStrings::default(),
    };
    for module in &modules {
        resolver.check_imports(module);
        resolver.check_reexports(module, &module.index);
        resolver.collect_static_dependencies(module, &module.index);
        let imports = linked.import_environment(&module.path, &module.file);
        let semantics =
            crate::annotations::AnnotationSemantics::from_source(&module.file, Some(&imports));
        resolver.static_paths = ConstantStrings::new(
            &module.file.statements,
            &semantics,
            Some(
                compile_time
                    .clone_context()
                    .with_current_module(&module.path),
            ),
        );
        resolver.check_module_expressions(module);
    }
    let dependencies = std::mem::take(&mut resolver.dependencies);
    let public_namespace_imports = std::mem::take(&mut resolver.public_namespace_imports);
    drop(resolver);

    let modules = modules
        .into_iter()
        .enumerate()
        .map(|(module_index, module)| {
            let module_dependencies = dependencies.get(&module.path).cloned().unwrap_or_default();
            ProjectModuleNode {
                path: module.path.clone(),
                ast: module.file,
                static_dependencies: module_dependencies.static_dependencies,
                dynamic_dependencies: module_dependencies.dynamic_dependencies,
                namespace_imports: public_namespace_imports
                    .get(&module.path)
                    .cloned()
                    .unwrap_or_default(),
                exports: export_candidates[module_index]
                    .iter()
                    .map(|(name, candidate)| {
                        namespace_export_from_candidate(name.clone(), candidate.clone())
                    })
                    .collect(),
            }
        })
        .collect::<Vec<_>>();
    let initialization = ModuleInitializationAnalyzer::new(&modules, &by_path, &export_candidates);
    let (global_extensions, global_extension_conflicts) =
        collect_global_extensions(&initialization, &mut diagnostics);
    diagnostics.extend(initialization.analyze());

    ProjectModuleGraph {
        modules,
        diagnostics,
        parse_failures,
        global_extensions,
        global_extension_conflicts,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct RuntimeBindingKey {
    pub(super) module: usize,
    pub(super) name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ModuleEvaluationState {
    NotStarted,
    VisitingDependencies,
    Evaluating,
    Evaluated,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum InitializationBinding {
    Module(RuntimeBindingKey),
    Local(usize, String),
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum InitializationValue {
    ImportPromise(usize),
    Constructor(Rc<InitializationClass>),
}

#[derive(PartialEq, Eq)]
pub(super) struct InitializationClass {
    pub(super) module: usize,
    pub(super) span: Span,
    pub(super) scopes: Vec<Rc<InitializationScope>>,
    pub(super) members: Vec<ClassMember>,
    pub(super) derived: bool,
    pub(super) base: Option<Rc<InitializationClass>>,
}

#[derive(PartialEq, Eq)]
pub(super) struct InitializationScope {
    pub(super) id: usize,
    pub(super) names: HashSet<String>,
    pub(super) imports: ModuleRuntimeImports,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct ModuleWaitEdge {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NamedRuntimeImport {
    pub(super) target: usize,
    pub(super) imported: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ModuleRuntimeImports {
    pub(super) named: HashMap<String, NamedRuntimeImport>,
    pub(super) namespaces: HashMap<String, usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct ModuleTdzDiagnosticKey {
    pub(super) path: PathBuf,
    pub(super) span: Span,
    pub(super) binding_module: usize,
    pub(super) binding_name: String,
}

pub(super) struct ModuleInitializationAnalyzer<'a> {
    pub(super) modules: &'a [ProjectModuleNode],
    pub(super) by_path: &'a HashMap<PathBuf, usize>,
    pub(super) exports: &'a [BTreeMap<String, NamespaceCandidate>],
    pub(super) runtime_imports: Vec<ModuleRuntimeImports>,
    pub(super) runtime_dependencies: Vec<Vec<usize>>,
    pub(super) local_scopes: Vec<Rc<InitializationScope>>,
    pub(super) next_scope: usize,
    pub(super) evaluation_states: Vec<ModuleEvaluationState>,
    pub(super) initialized_bindings: Vec<HashSet<String>>,
    pub(super) diagnostics: Vec<ProjectDiagnostic>,
    pub(super) seen: HashSet<ModuleTdzDiagnosticKey>,
    pub(super) suspensions: usize,
    pub(super) flow: InitializationFlow,
    pub(super) definite: bool,
    pub(super) active_calls: HashSet<(usize, Span)>,
    pub(super) current_constructor: Option<Rc<InitializationClass>>,
    pub(super) call_suspension_limit: Option<usize>,
    pub(super) binding_values: HashMap<InitializationBinding, InitializationValue>,
    pub(super) wait_edges: HashSet<ModuleWaitEdge>,
    pub(super) wait_collectors: Vec<HashSet<ModuleWaitEdge>>,
}

impl<'a> ModuleInitializationAnalyzer<'a> {
    pub(super) fn new(
        modules: &'a [ProjectModuleNode],
        by_path: &'a HashMap<PathBuf, usize>,
        exports: &'a [BTreeMap<String, NamespaceCandidate>],
    ) -> Self {
        let mut analyzer = Self {
            modules,
            by_path,
            exports,
            runtime_imports: Vec::new(),
            runtime_dependencies: Vec::new(),
            local_scopes: Vec::new(),
            next_scope: 0,
            evaluation_states: Vec::new(),
            initialized_bindings: Vec::new(),
            diagnostics: Vec::new(),
            seen: HashSet::new(),
            suspensions: 0,
            flow: InitializationFlow::NORMAL,
            definite: true,
            active_calls: HashSet::new(),
            current_constructor: None,
            call_suspension_limit: None,
            binding_values: HashMap::new(),
            wait_edges: HashSet::new(),
            wait_collectors: Vec::new(),
        };
        analyzer.runtime_dependencies = (0..modules.len())
            .map(|module| analyzer.runtime_dependency_order(module))
            .collect::<Vec<_>>();
        analyzer.runtime_imports = (0..modules.len())
            .map(|module| analyzer.collect_runtime_imports(module, &modules[module].ast.statements))
            .collect::<Vec<_>>();
        analyzer
    }

    pub(super) fn analyze(mut self) -> Vec<ProjectDiagnostic> {
        let roots = module_entries(&self.runtime_dependencies);
        for root in roots {
            self.reset_evaluation();
            self.visit_module(root);
        }
        self.report_initialization_deadlocks();
        self.diagnostics
    }

    pub(super) fn runtime_dependency_order(&self, module: usize) -> Vec<usize> {
        let mut dependencies = self.modules[module]
            .static_dependencies
            .iter()
            .filter(|dependency| dependency.kind == ModuleDependencyKind::Static)
            .filter_map(|dependency| {
                let ModuleDependencyTarget::Project(path) = &dependency.target else {
                    return None;
                };
                self.by_path
                    .get(path)
                    .copied()
                    .map(|target| (dependency.span.start, target))
            })
            .collect::<Vec<_>>();
        dependencies.sort_unstable();
        let mut seen = HashSet::new();
        dependencies.retain(|(_, target)| seen.insert(*target));
        dependencies.into_iter().map(|(_, target)| target).collect()
    }

    pub(super) fn dependency_target(&self, module: usize, specifier: &str) -> Option<usize> {
        let mut targets = self.modules[module]
            .static_dependencies
            .iter()
            .filter(|dependency| {
                dependency.kind == ModuleDependencyKind::Static && dependency.specifier == specifier
            })
            .filter_map(|dependency| {
                let ModuleDependencyTarget::Project(path) = &dependency.target else {
                    return None;
                };
                self.by_path.get(path).copied()
            })
            .collect::<Vec<_>>();
        targets.sort_unstable();
        targets.dedup();
        let [target] = targets.as_slice() else {
            return None;
        };
        Some(*target)
    }

    pub(super) fn collect_runtime_imports(
        &self,
        module: usize,
        statements: &[Statement],
    ) -> ModuleRuntimeImports {
        let mut imports = ModuleRuntimeImports::default();
        for statement in statements {
            let StatementKind::Import(import) = &statement.kind else {
                continue;
            };
            if import.is_type_only {
                continue;
            }
            let Some(target) = self.dependency_target(module, &import.source.value) else {
                continue;
            };
            if let Some(default) = import
                .default_import
                .as_ref()
                .filter(|_| !export_is_macro(&self.exports[target], "default"))
            {
                imports.named.insert(
                    default.name.clone(),
                    NamedRuntimeImport {
                        target,
                        imported: "default".to_owned(),
                    },
                );
            }
            if let Some(namespace) = &import.namespace_import {
                imports.namespaces.insert(namespace.name.clone(), target);
            }
            for specifier in &import.named_imports {
                if specifier.is_type_only {
                    continue;
                }
                let imported = module_export_name(&specifier.imported);
                if export_is_macro(&self.exports[target], &imported) {
                    continue;
                }
                let local = specifier
                    .local
                    .as_ref()
                    .map_or_else(|| imported.clone(), |local| local.name.clone());
                imports
                    .named
                    .insert(local, NamedRuntimeImport { target, imported });
            }
        }
        imports
    }

    pub(super) fn dynamic_import_target(&self, module: usize, span: Span) -> Option<usize> {
        self.modules[module]
            .dynamic_dependencies
            .iter()
            .find(|dependency| {
                dependency.kind == ModuleDependencyKind::Dynamic && dependency.span == span
            })
            .and_then(|dependency| match &dependency.target {
                ModuleDependencyTarget::Project(path) => self.by_path.get(path).copied(),
                ModuleDependencyTarget::StandardLibrary | ModuleDependencyTarget::Unresolved => {
                    None
                }
            })
    }

    pub(super) fn initialization_binding(
        &self,
        module: usize,
        name: &str,
    ) -> Option<InitializationBinding> {
        if let Some(imports) = self.imports_for_name(module, name) {
            if let Some(import) = imports.named.get(name) {
                return self
                    .resolve_export_binding(import.target, &import.imported, &mut HashSet::new())
                    .map(InitializationBinding::Module);
            }
            return Some(InitializationBinding::Module(RuntimeBindingKey {
                module,
                name: name.to_owned(),
            }));
        }
        let scope = self
            .local_scopes
            .iter()
            .rev()
            .find(|scope| scope.names.contains(name))?;
        Some(InitializationBinding::Local(scope.id, name.to_owned()))
    }

    pub(super) fn binding_value(&self, module: usize, name: &str) -> Option<InitializationValue> {
        self.binding_values
            .get(&self.initialization_binding(module, name)?)
            .cloned()
    }

    pub(super) fn set_binding_value(
        &mut self,
        module: usize,
        name: &str,
        value: Option<InitializationValue>,
    ) {
        let Some(key) = self.initialization_binding(module, name) else {
            return;
        };
        if let Some(value) = value {
            self.binding_values.insert(key, value);
        } else {
            self.binding_values.remove(&key);
        }
    }

    pub(super) fn assign_binding_value(
        &mut self,
        module: usize,
        operand: &Expression,
        value: Option<InitializationValue>,
    ) {
        match &operand.kind {
            ExpressionKind::Identifier(name) => self.set_binding_value(module, &name.name, value),
            ExpressionKind::Parenthesized(inner) => self.assign_binding_value(module, inner, value),
            _ => {}
        }
    }

    pub(super) fn record_top_level_await(
        &mut self,
        module: usize,
        value: Option<InitializationValue>,
        span: Span,
    ) {
        if self.flow != InitializationFlow::NORMAL || self.call_suspension_limit.is_some() {
            return;
        }
        if let Some(InitializationValue::ImportPromise(target)) = value {
            let edge = ModuleWaitEdge {
                from: module,
                to: target,
                span,
            };
            if let Some(collector) = self.wait_collectors.last_mut() {
                collector.insert(edge);
            } else if self.definite {
                self.wait_edges.insert(edge);
            }
        }
    }

    pub(super) fn commit_wait_edges(&mut self, edges: Vec<ModuleWaitEdge>) {
        if let Some(collector) = self.wait_collectors.last_mut() {
            collector.extend(edges);
        } else {
            self.wait_edges.extend(edges);
        }
    }

    pub(super) fn report_initialization_deadlocks(&mut self) {
        if self.wait_edges.is_empty() {
            return;
        }
        let mut dependencies = self.runtime_dependencies.clone();
        let mut awaits = vec![Vec::new(); self.modules.len()];
        for edge in &self.wait_edges {
            dependencies[edge.from].push(edge.to);
            awaits[edge.from].push(edge);
        }
        let mut diagnostics = Vec::new();
        for component in strongly_connected_module_components(&dependencies) {
            let members = component.iter().copied().collect::<HashSet<_>>();
            let Some(edge) = component
                .iter()
                .flat_map(|&member| &awaits[member])
                .filter(|edge| members.contains(&edge.to))
                .min_by_key(|edge| {
                    (
                        &self.modules[edge.from].path,
                        edge.span.start,
                        edge.span.end,
                        &self.modules[edge.to].path,
                    )
                })
            else {
                continue;
            };
            let mut paths = component
                .iter()
                .map(|module| self.modules[*module].path.display().to_string())
                .collect::<Vec<_>>();
            paths.sort();
            let description = paths
                .iter()
                .map(|path| format!("`{path}`"))
                .collect::<Vec<_>>()
                .join(", ");
            diagnostics.push(ProjectDiagnostic {
                path: self.modules[edge.from].path.clone(),
                diagnostic: Diagnostic::error_with_code(
                    edge.span,
                    "module-initialization-deadlock",
                    format!(
                        "module initialization deadlock: top-level await waits on an initialization cycle involving {description}"
                    ),
                ),
            });
        }
        diagnostics.sort_unstable_by(|left, right| left.path.cmp(&right.path));
        self.diagnostics.extend(diagnostics);
    }

    pub(super) fn reset_evaluation(&mut self) {
        self.binding_values.clear();
        self.evaluation_states = vec![ModuleEvaluationState::NotStarted; self.modules.len()];
        self.initialized_bindings = vec![HashSet::new(); self.modules.len()];
    }

    pub(super) fn visit_module(&mut self, module: usize) {
        if self.evaluation_states[module] != ModuleEvaluationState::NotStarted {
            return;
        }
        self.evaluation_states[module] = ModuleEvaluationState::VisitingDependencies;
        for name in self.hoisted_function_bindings(module) {
            self.initialize_binding(module, &name);
        }
        let dependencies = self.runtime_dependencies[module].clone();
        for dependency in dependencies {
            self.visit_module(dependency);
        }
        self.evaluation_states[module] = ModuleEvaluationState::Evaluating;
        self.suspensions = 0;
        self.flow = InitializationFlow::NORMAL;
        let statements = self.modules[module].ast.statements.clone();
        self.execute_statements(module, &statements);
        self.evaluation_states[module] = ModuleEvaluationState::Evaluated;
    }

    pub(super) fn execute_path(
        &mut self,
        definite: bool,
        execute: impl FnOnce(&mut Self),
    ) -> InitializationFlow {
        let skipped = (!definite).then(|| self.binding_values.clone());
        if !definite {
            self.wait_collectors.push(HashSet::new());
        }
        let flow = self.execute_branch(definite, execute);
        if !definite {
            self.wait_collectors.pop();
        }
        if let Some(skipped) = skipped {
            self.binding_values
                .retain(|key, target| skipped.get(key) == Some(target));
        }
        flow
    }

    pub(super) fn execute_branch(
        &mut self,
        definite: bool,
        execute: impl FnOnce(&mut Self),
    ) -> InitializationFlow {
        let previous_flow = std::mem::replace(&mut self.flow, InitializationFlow::NORMAL);
        let previous_definite = self.definite;
        self.definite &= definite;
        execute(self);
        self.definite = previous_definite;
        std::mem::replace(&mut self.flow, previous_flow)
    }

    pub(super) fn execute_on_completion(
        &mut self,
        completions: InitializationFlow,
        execute: impl FnOnce(&mut Self),
    ) {
        if self.flow.intersects(completions) {
            let bypassed = self.flow.without(completions);
            let executed = self.execute_path(bypassed == InitializationFlow::NONE, execute);
            self.flow = bypassed.union(executed);
        }
    }

    pub(super) fn execute_conditional(
        &mut self,
        condition: Option<bool>,
        when_true: impl FnOnce(&mut Self),
        when_false: impl FnOnce(&mut Self),
    ) {
        self.execute_on_completion(InitializationFlow::NORMAL, |analyzer| match condition {
            Some(true) => when_true(analyzer),
            Some(false) => when_false(analyzer),
            None => {
                let before = analyzer.binding_values.clone();
                analyzer.wait_collectors.push(HashSet::new());
                let taken = analyzer.execute_branch(false, when_true);
                let taken_edges = analyzer
                    .wait_collectors
                    .pop()
                    .expect("active wait edge collector");
                let taken_targets = std::mem::replace(&mut analyzer.binding_values, before);
                analyzer.wait_collectors.push(HashSet::new());
                let skipped = analyzer.execute_branch(false, when_false);
                let skipped_edges = analyzer
                    .wait_collectors
                    .pop()
                    .expect("active wait edge collector");
                analyzer
                    .binding_values
                    .retain(|key, target| taken_targets.get(key) == Some(target));
                let common = taken_edges
                    .iter()
                    .filter(|edge| {
                        skipped_edges
                            .iter()
                            .any(|other| other.from == edge.from && other.to == edge.to)
                    })
                    .copied()
                    .collect();
                analyzer.commit_wait_edges(common);
                analyzer.flow = taken.union(skipped);
            }
        });
    }

    pub(super) fn execute_statements(&mut self, module: usize, statements: &[Statement]) {
        let mut async_dispose = false;
        for statement in statements {
            if !self.flow.intersects(InitializationFlow::NORMAL) {
                break;
            }
            self.execute_statement(module, statement);
            async_dispose |= matches!(&statement.kind, StatementKind::Using(declaration) if declaration.is_await);
        }
        self.suspensions += usize::from(async_dispose);
    }

    pub(super) fn hoisted_function_bindings(&self, module: usize) -> Vec<String> {
        let mut names = Vec::new();
        for statement in &self.modules[module].ast.statements {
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
            let StatementKind::Function(function) = &declaration.kind else {
                continue;
            };
            let name = if function.name.name.is_empty() {
                "default".to_owned()
            } else {
                function.name.name.clone()
            };
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    pub(super) fn execute_statement(&mut self, module: usize, statement: &Statement) {
        self.execute_on_completion(InitializationFlow::NORMAL, |analyzer| {
            analyzer.execute_statement_kind(module, statement);
        });
    }

    pub(super) fn execute_statement_kind(&mut self, module: usize, statement: &Statement) {
        match &statement.kind {
            StatementKind::Export(export) => self.execute_export(module, export),
            StatementKind::Function(function) => {
                let name = if function.name.name.is_empty() {
                    "default"
                } else {
                    &function.name.name
                };
                self.initialize_binding(module, name);
            }
            StatementKind::Class(class) => {
                let value = self.execute_class(
                    module,
                    class.span,
                    Some(&class.name),
                    class.extends.as_ref(),
                    &class.members,
                );
                let name = if class.name.name.is_empty() {
                    "default"
                } else {
                    &class.name.name
                };
                self.set_binding_value(module, name, Some(InitializationValue::Constructor(value)));
                self.initialize_binding(module, name);
            }
            StatementKind::Enum(enum_declaration) => {
                for initializer in enum_declaration
                    .members
                    .iter()
                    .filter_map(|member| member.initializer.as_ref())
                {
                    self.check_definite_expression(module, initializer);
                }
                self.initialize_binding(module, &enum_declaration.name.name);
            }
            StatementKind::Namespace(namespace) => {
                if let Some(name) = namespace.name.segments.first() {
                    self.initialize_binding(module, &name.name);
                }
                self.execute_scope(module, &namespace.body);
            }
            StatementKind::Variable(variable) => {
                self.execute_variable(module, variable);
            }
            StatementKind::Using(using_statement) => {
                for declaration in &using_statement.declarations {
                    self.check_definite_expression(module, &declaration.initializer);
                    self.initialize_binding(module, &declaration.name.name);
                }
            }
            StatementKind::Expression(expression) => {
                self.check_definite_expression(module, &expression.expression);
            }
            StatementKind::Block(block) => self.execute_scope(module, &block.statements),
            StatementKind::If(branch) => {
                self.check_definite_expression(module, &branch.condition);
                self.execute_conditional(
                    definite_boolean(&branch.condition),
                    |analyzer| analyzer.execute_statement(module, &branch.then_branch),
                    |analyzer| {
                        if let Some(otherwise) = &branch.else_branch {
                            analyzer.execute_statement(module, otherwise);
                        }
                    },
                );
            }
            StatementKind::While(loop_statement) => {
                self.execute_pretested_loop(
                    module,
                    Some(&loop_statement.condition),
                    &loop_statement.body,
                    None,
                );
            }
            StatementKind::DoWhile(loop_statement) => {
                self.execute_statement(module, &loop_statement.body);
                self.execute_on_completion(InitializationFlow::LOOP_TAIL, |analyzer| {
                    analyzer.check_definite_expression(module, &loop_statement.condition);
                    if definite_boolean(&loop_statement.condition) == Some(true) {
                        analyzer.flow = analyzer
                            .flow
                            .replace(InitializationFlow::NORMAL, InitializationFlow::REPEATS);
                    }
                });
                self.flow = self
                    .flow
                    .replace(InitializationFlow::BREAK, InitializationFlow::NORMAL);
            }
            StatementKind::For(loop_statement) => self.execute_for(module, loop_statement),
            StatementKind::ForIn(loop_statement) => {
                self.execute_for_each(
                    module,
                    &loop_statement.binding,
                    &loop_statement.expression,
                    &loop_statement.body,
                    loop_statement.expression.literal_iteration_nonempty(true),
                    false,
                );
            }
            StatementKind::ForOf(loop_statement) => {
                self.execute_for_each(
                    module,
                    &loop_statement.binding,
                    &loop_statement.expression,
                    &loop_statement.body,
                    loop_statement.expression.literal_iteration_nonempty(false),
                    loop_statement.is_await,
                );
            }
            StatementKind::Try(try_statement) => self.execute_try(module, try_statement),
            StatementKind::Break(_) => self.flow = InitializationFlow::BREAK,
            StatementKind::Continue(_) => self.flow = InitializationFlow::CONTINUE,
            StatementKind::Import(_)
            | StatementKind::Interface(_)
            | StatementKind::TypeAlias(_)
            | StatementKind::Annotation(_)
            | StatementKind::Macro(_)
            | StatementKind::DeclareGlobal(_)
            | StatementKind::Empty => {}
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    self.check_definite_expression(module, argument);
                }
                self.flow = self
                    .flow
                    .replace(InitializationFlow::NORMAL, InitializationFlow::RETURN);
            }
        }
    }

    pub(super) fn execute_variable(&mut self, module: usize, variable: &VariableStatement) {
        for declaration in &variable.declarations {
            let value = declaration
                .initializer
                .as_ref()
                .and_then(|initializer| self.evaluate_expression(module, initializer));
            if self.flow.intersects(InitializationFlow::NORMAL) {
                self.suspensions += usize::from(binding_pattern_contains_top_level_await(
                    &declaration.pattern,
                ));
            }
            for (name, _) in binding_names(&declaration.pattern) {
                let value = declaration.pattern.as_identifier().and(value.clone());
                self.set_binding_value(module, &name, value);
                self.initialize_binding(module, &name);
            }
        }
    }

    pub(super) fn execute_for(&mut self, module: usize, loop_statement: &ForStatement) {
        let names = match &loop_statement.initializer {
            Some(ForInitializer::Variable(variable)) => variable
                .declarations
                .iter()
                .flat_map(|declaration| binding_names(&declaration.pattern))
                .map(|(name, _)| name)
                .collect(),
            _ => HashSet::new(),
        };
        self.push_scope(names, ModuleRuntimeImports::default());
        match &loop_statement.initializer {
            Some(ForInitializer::Variable(variable)) => self.execute_variable(module, variable),
            Some(ForInitializer::Expression(expression)) => {
                self.check_definite_expression(module, expression);
            }
            None => {}
        }
        self.execute_pretested_loop(
            module,
            loop_statement.condition.as_ref(),
            &loop_statement.body,
            loop_statement.update.as_ref(),
        );
        self.pop_scope();
    }

    pub(super) fn execute_pretested_loop(
        &mut self,
        module: usize,
        condition: Option<&Expression>,
        body: &Statement,
        update: Option<&Expression>,
    ) {
        if let Some(condition) = condition {
            self.check_definite_expression(module, condition);
        }
        let condition = condition.map_or(Some(true), definite_boolean);
        self.execute_conditional(
            condition,
            |analyzer| {
                analyzer.execute_statement(module, body);
                analyzer.execute_on_completion(InitializationFlow::LOOP_TAIL, |analyzer| {
                    if let Some(update) = update {
                        analyzer.check_definite_expression(module, update);
                    }
                    if condition == Some(true) {
                        analyzer.flow = analyzer
                            .flow
                            .replace(InitializationFlow::LOOP_TAIL, InitializationFlow::REPEATS);
                    }
                });
                analyzer.flow = analyzer
                    .flow
                    .replace(InitializationFlow::BREAK, InitializationFlow::NORMAL);
            },
            |_| {},
        );
    }

    pub(super) fn execute_for_each(
        &mut self,
        module: usize,
        binding: &ForEachBinding,
        source: &Expression,
        body: &Statement,
        nonempty: Option<bool>,
        is_await: bool,
    ) {
        self.check_definite_expression(module, source);
        self.execute_on_completion(InitializationFlow::NORMAL, |analyzer| {
            analyzer.suspensions += usize::from(is_await);
            analyzer.execute_conditional(
                nonempty,
                |analyzer| {
                    analyzer.execute_for_each_iteration(module, binding, body);
                    analyzer.flow = analyzer.flow.replace(
                        InitializationFlow::LOOP_TAIL.union(InitializationFlow::BREAK),
                        InitializationFlow::NORMAL,
                    );
                },
                |_| {},
            );
        });
    }

    pub(super) fn execute_for_each_iteration(
        &mut self,
        module: usize,
        binding: &ForEachBinding,
        body: &Statement,
    ) {
        let names = match binding {
            ForEachBinding::Variable(variable) => variable
                .declarations
                .iter()
                .flat_map(|declaration| binding_names(&declaration.pattern))
                .map(|(name, _)| name)
                .collect(),
            ForEachBinding::Expression(_) => HashSet::new(),
        };
        self.push_scope(names, ModuleRuntimeImports::default());
        match binding {
            ForEachBinding::Variable(variable) => self.execute_variable(module, variable),
            ForEachBinding::Expression(target) => {
                self.check_definite_expression(module, target);
                self.assign_binding_value(module, target, None);
            }
        }
        self.execute_statement(module, body);
        self.pop_scope();
    }

    pub(super) fn execute_try(&mut self, module: usize, try_statement: &TryStatement) {
        let before_try = self.suspensions;
        self.execute_scope(module, &try_statement.body.statements);
        if self.suspensions != before_try {
            for clause in &try_statement.catch_clauses {
                let handled = self.execute_path(false, |analyzer| {
                    let guard = clause
                        .parameter
                        .as_ref()
                        .and_then(|parameter| parameter.guard.as_ref());
                    if let Some(guard) = guard {
                        analyzer.check_definite_expression(module, guard);
                    }
                    analyzer.execute_conditional(
                        guard.map_or(Some(true), definite_boolean),
                        |analyzer| analyzer.execute_scope(module, &clause.body.statements),
                        |_| {},
                    );
                });
                self.flow = self.flow.union(handled);
            }
        }
        if let Some(finally) = &try_statement.finally_body {
            let exits = self.flow.without(InitializationFlow::REPEATS);
            self.execute_on_completion(exits, |analyzer| {
                analyzer.execute_scope(module, &finally.statements);
                analyzer.flow = analyzer.flow.replace(InitializationFlow::NORMAL, exits);
            });
        }
    }

    pub(super) fn execute_scope(&mut self, module: usize, statements: &[Statement]) {
        let mut names = statements
            .iter()
            .flat_map(|statement| {
                let declaration = match &statement.kind {
                    StatementKind::Export(ExportDeclaration {
                        kind: ExportKind::Declaration(inner),
                        ..
                    }) => inner,
                    _ => statement,
                };
                declaration_export_names(declaration)
                    .into_iter()
                    .filter_map(|(name, kinds, _)| kinds.has_value().then_some(name))
            })
            .collect::<HashSet<_>>();
        for statement in statements {
            if let StatementKind::Using(using) = &statement.kind {
                names.extend(
                    using
                        .declarations
                        .iter()
                        .map(|declaration| declaration.name.name.clone()),
                );
            }
        }
        let imports = self.collect_runtime_imports(module, statements);
        self.push_scope(names, imports);
        self.execute_statements(module, statements);
        self.pop_scope();
    }

    pub(super) fn push_scope(&mut self, names: HashSet<String>, imports: ModuleRuntimeImports) {
        self.local_scopes.push(Rc::new(InitializationScope {
            id: self.next_scope,
            names,
            imports,
        }));
        self.next_scope += 1;
    }

    pub(super) fn pop_scope(&mut self) {
        let scope = self
            .local_scopes
            .pop()
            .expect("active initialization scope");
        if Rc::strong_count(&scope) == 1 {
            for name in &scope.names {
                self.binding_values
                    .remove(&InitializationBinding::Local(scope.id, name.clone()));
            }
        }
    }

    pub(super) fn execute_export(&mut self, module: usize, export: &ExportDeclaration) {
        match &export.kind {
            ExportKind::Declaration(declaration) | ExportKind::DefaultDeclaration(declaration) => {
                self.execute_statement(module, declaration);
            }
            ExportKind::DefaultExpression(expression) => {
                let value = self.evaluate_expression(module, expression);
                self.set_binding_value(module, "default", value);
                self.initialize_binding(module, "default");
            }
            ExportKind::Named { .. } | ExportKind::All { .. } => {}
        }
    }

    pub(super) fn execute_class(
        &mut self,
        module: usize,
        span: Span,
        name: Option<&Identifier>,
        heritage: Option<&ClassHeritage>,
        members: &[ClassMember],
    ) -> Rc<InitializationClass> {
        let name = name.filter(|name| !name.name.is_empty());
        self.push_scope(
            name.iter().map(|name| name.name.clone()).collect(),
            ModuleRuntimeImports::default(),
        );
        let base = match heritage {
            Some(ClassHeritage::Expression(expression)) => {
                self.evaluate_expression(module, expression)
            }
            Some(ClassHeritage::Type(ty)) => match &ty.kind {
                TypeNodeKind::Named { name, .. } => self.binding_value(module, &name.name),
                TypeNodeKind::Qualified { name, .. } => match name.segments.as_slice() {
                    [namespace, member] => self
                        .namespace_member_binding(module, &namespace.name, &member.name)
                        .and_then(|binding| {
                            self.binding_values
                                .get(&InitializationBinding::Module(binding))
                                .cloned()
                        }),
                    _ => None,
                },
                _ => None,
            },
            None => None,
        };
        let class = Rc::new(InitializationClass {
            module,
            span,
            scopes: self.local_scopes.clone(),
            members: members.to_vec(),
            derived: heritage.is_some(),
            base: match base {
                Some(InitializationValue::Constructor(class)) => Some(class),
                _ => None,
            },
        });
        for name in members
            .iter()
            .filter_map(|member| member.kind.computed_name())
        {
            self.check_definite_expression(module, name);
        }
        if let Some(name) = name {
            self.set_binding_value(
                module,
                &name.name,
                Some(InitializationValue::Constructor(Rc::clone(&class))),
            );
        }
        for member in members {
            match &member.kind {
                ClassMemberKind::Field(field) if field.modifiers.is_static => {
                    if let Some(initializer) = &field.initializer {
                        self.check_definite_expression(module, initializer);
                    }
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.execute_on_completion(InitializationFlow::NORMAL, |analyzer| {
                        analyzer.execute_scope(module, &block.body.statements);
                    });
                }
                _ => {}
            }
        }
        self.pop_scope();
        class
    }

    pub(super) fn with_class_scope(
        &mut self,
        class: &InitializationClass,
        execute: impl FnOnce(&mut Self),
    ) {
        let caller_scopes = std::mem::replace(&mut self.local_scopes, class.scopes.clone());
        execute(self);
        self.local_scopes = caller_scopes;
    }

    pub(super) fn execute_instance_fields(&mut self, class: &InitializationClass) {
        for member in &class.members {
            if let ClassMemberKind::Field(field) = &member.kind {
                if !field.modifiers.is_static {
                    if let Some(value) = &field.initializer {
                        self.check_definite_expression(class.module, value);
                    }
                }
            }
        }
    }

    pub(super) fn execute_constructor(
        &mut self,
        class: &Rc<InitializationClass>,
        arguments: &[CallArgument],
        trailing: bool,
    ) {
        let key = (class.module, class.span);
        if !self.active_calls.insert(key) {
            self.flow = self.flow.union(InitializationFlow::REPEATS);
            return;
        }
        let outer_constructor = self.current_constructor.replace(Rc::clone(class));
        self.with_class_scope(class, |analyzer| {
            analyzer.execute_callable(false, |analyzer| {
                if !class.derived {
                    analyzer.execute_instance_fields(class);
                }
                let mut constructors =
                    class
                        .members
                        .iter()
                        .filter_map(|member| match &member.kind {
                            ClassMemberKind::Constructor(constructor) => Some(constructor),
                            _ => None,
                        });
                analyzer.execute_on_completion(InitializationFlow::NORMAL, |analyzer| {
                    match (constructors.next(), constructors.next()) {
                        (Some(constructor), None) => analyzer.execute_parameters(
                            class.module,
                            &constructor.parameters,
                            arguments,
                            trailing,
                            |analyzer| {
                                analyzer.execute_scope(class.module, &constructor.body.statements);
                            },
                        ),
                        (None, _) if class.derived => {
                            analyzer.execute_super_constructor(class, arguments, trailing)
                        }
                        _ => {}
                    }
                });
            })
        });
        self.current_constructor = outer_constructor;
        self.active_calls.remove(&key);
    }

    pub(super) fn execute_super_constructor(
        &mut self,
        class: &Rc<InitializationClass>,
        arguments: &[CallArgument],
        trailing: bool,
    ) {
        if let Some(base) = &class.base {
            self.execute_constructor(base, arguments, trailing);
        }
        self.execute_on_completion(InitializationFlow::NORMAL, |analyzer| {
            analyzer.with_class_scope(class, |analyzer| analyzer.execute_instance_fields(class));
        });
    }

    pub(super) fn initialize_binding(&mut self, module: usize, name: &str) {
        if self.definite && self.flow == InitializationFlow::NORMAL && self.local_scopes.is_empty()
        {
            self.initialized_bindings[module].insert(name.to_owned());
        }
    }

    pub(super) fn check_definite_expression(&mut self, module: usize, expression: &Expression) {
        self.evaluate_expression(module, expression);
    }

    pub(super) fn evaluate_expression(
        &mut self,
        module: usize,
        expression: &Expression,
    ) -> Option<InitializationValue> {
        let mut value = None;
        self.execute_on_completion(InitializationFlow::NORMAL, |analyzer| {
            value = analyzer.execute_expression_kind(module, expression);
        });
        value
    }

    pub(super) fn execute_expression_kind(
        &mut self,
        module: usize,
        expression: &Expression,
    ) -> Option<InitializationValue> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                self.check_identifier_read(module, identifier, identifier.span);
                return self.binding_value(module, &identifier.name);
            }
            ExpressionKind::IntLiteral(_)
            | ExpressionKind::FloatLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral
            | ExpressionKind::This
            | ExpressionKind::Super => {}
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            self.check_definite_expression(module, expression);
                        }
                        ArrayElement::Spread(spread) => {
                            self.check_definite_expression(module, &spread.argument);
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => return self.evaluate_expression(module, inner),
            ExpressionKind::Unary { operand, .. } => {
                self.check_definite_expression(module, operand);
            }
            ExpressionKind::Update { operand, .. } => {
                self.check_definite_expression(module, operand);
                self.assign_binding_value(module, operand, None);
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                self.check_definite_expression(module, left);
                let evaluate_right = match operator {
                    BinaryOperator::LogicalAnd => definite_boolean(left),
                    BinaryOperator::LogicalOr => definite_boolean(left).map(|value| !value),
                    BinaryOperator::NullishCoalescing => None,
                    _ => Some(true),
                };
                self.execute_conditional(
                    evaluate_right,
                    |analyzer| analyzer.check_definite_expression(module, right),
                    |_| {},
                );
            }
            ExpressionKind::InstanceOf { value, .. } => {
                self.check_definite_expression(module, value);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.check_definite_expression(module, condition);
                self.execute_conditional(
                    definite_boolean(condition),
                    |analyzer| analyzer.check_definite_expression(module, when_true),
                    |analyzer| analyzer.check_definite_expression(module, when_false),
                );
            }
            ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                self.check_definite_expression(module, target);
                let conditional = matches!(
                    operator,
                    AssignmentOperator::LogicalAndAssign
                        | AssignmentOperator::LogicalOrAssign
                        | AssignmentOperator::NullishAssign
                );
                let mut assigned = None;
                self.execute_conditional(
                    (!conditional).then_some(true),
                    |analyzer| {
                        let value = analyzer.evaluate_expression(module, value);
                        if *operator == AssignmentOperator::Assign {
                            assigned = value;
                        }
                        analyzer.assign_binding_value(module, target, assigned.clone());
                    },
                    |_| {},
                );
                return assigned;
            }
            ExpressionKind::Call {
                callee,
                arguments,
                optional,
                ..
            } => {
                let callable = self.evaluate_expression(module, callee);
                self.execute_conditional(
                    (!*optional).then_some(true),
                    |analyzer| analyzer.execute_call(module, expression, arguments, callable),
                    |_| {},
                );
            }
            ExpressionKind::Member {
                object, property, ..
            } => {
                if let Some(namespace) = self.namespace_import_name(module, object) {
                    return self.check_namespace_member(
                        module,
                        namespace,
                        &property.name,
                        property.span,
                    );
                } else {
                    self.check_definite_expression(module, object);
                }
            }
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                if let Some(namespace) = self.namespace_import_name(module, object) {
                    if let ExpressionKind::StringLiteral(property) = &index.kind {
                        return self.check_namespace_member(
                            module,
                            namespace,
                            &property.value,
                            property.span,
                        );
                    } else {
                        self.check_definite_expression(module, object);
                    }
                } else {
                    self.check_definite_expression(module, object);
                }
                self.execute_conditional(
                    (!*optional).then_some(true),
                    |analyzer| analyzer.check_definite_expression(module, index),
                    |_| {},
                );
            }
            ExpressionKind::New {
                callee, arguments, ..
            } => {
                let callable = self.evaluate_expression(module, callee);
                self.execute_call(module, expression, arguments, callable);
            }
            ExpressionKind::Await(inner) => {
                let value = self.evaluate_expression(module, inner);
                self.record_top_level_await(module, value, expression.span);
                self.suspensions += usize::from(self.flow.intersects(InitializationFlow::NORMAL));
            }
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.check_definite_expression(module, argument);
                }
                self.flow = self
                    .flow
                    .replace(InitializationFlow::NORMAL, InitializationFlow::YIELD);
            }
            ExpressionKind::Arrow(_) | ExpressionKind::Function(_) => {}
            ExpressionKind::Class(class) => {
                return Some(InitializationValue::Constructor(self.execute_class(
                    module,
                    class.span,
                    class.name.as_ref(),
                    class.extends.as_ref(),
                    &class.members,
                )));
            }
            ExpressionKind::Import(import) => {
                self.check_definite_expression(module, &import.argument);
                return self
                    .dynamic_import_target(module, import.span)
                    .map(InitializationValue::ImportPromise);
            }
            ExpressionKind::Quote(_) | ExpressionKind::Annotation(_) => {}
            ExpressionKind::As { expression, .. } => {
                return self.evaluate_expression(module, expression)
            }
            ExpressionKind::Match(match_expression) => {
                self.check_definite_expression(module, &match_expression.subject);
                self.execute_on_completion(InitializationFlow::NORMAL, |analyzer| {
                    analyzer.execute_match_arms(module, match_expression);
                });
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.check_definite_expression(module, expression);
                }
            }
        }
        None
    }

    pub(super) fn execute_match_arms(&mut self, module: usize, match_expression: &MatchExpression) {
        let subject = initialization_literal(&match_expression.subject);
        let mut exits = InitializationFlow::NONE;
        for arm in &match_expression.arms {
            let matches = definite_pattern_match(&arm.pattern, subject.as_ref());
            if matches == Some(false) {
                continue;
            }
            let mut try_next = matches.is_none();
            let selected = self.execute_path(
                matches == Some(true) && exits == InitializationFlow::NONE,
                |analyzer| {
                    let names = pattern_names(&arm.pattern).into_iter().collect();
                    analyzer.push_scope(names, ModuleRuntimeImports::default());
                    if let Some(guard) = &arm.guard {
                        analyzer.check_definite_expression(module, guard);
                    }
                    analyzer.execute_conditional(
                        arm.guard.as_ref().map_or(Some(true), definite_boolean),
                        |analyzer| match &arm.body {
                            MatchArmBody::Expression(expression) => {
                                analyzer.check_definite_expression(module, expression);
                            }
                            MatchArmBody::Block(block) => {
                                analyzer.execute_scope(module, &block.statements);
                            }
                        },
                        |analyzer| {
                            try_next = true;
                            analyzer.flow = InitializationFlow::NONE;
                        },
                    );
                    analyzer.pop_scope();
                },
            );
            exits = exits.union(selected);
            if !try_next {
                self.flow = exits.replace(InitializationFlow::YIELD, InitializationFlow::NORMAL);
                return;
            }
        }
        self.flow = exits
            .replace(InitializationFlow::YIELD, InitializationFlow::NORMAL)
            .union(InitializationFlow::NORMAL);
    }

    pub(super) fn execute_call(
        &mut self,
        module: usize,
        expression: &Expression,
        arguments: &[CallArgument],
        callable: Option<InitializationValue>,
    ) {
        for argument in arguments {
            match argument {
                CallArgument::Expression(expression) => {
                    self.check_definite_expression(module, expression);
                }
                CallArgument::Spread(spread) => {
                    self.check_definite_expression(module, &spread.argument);
                }
            }
        }
        self.execute_on_completion(InitializationFlow::NORMAL, |analyzer| {
            analyzer.check_definite_call(module, expression, callable);
        });
    }

    pub(super) fn check_definite_call(
        &mut self,
        module: usize,
        expression: &Expression,
        callable: Option<InitializationValue>,
    ) {
        let (callee, arguments, trailing_closure) = match &expression.kind {
            ExpressionKind::Call {
                callee,
                arguments,
                trailing_closure,
                ..
            }
            | ExpressionKind::New {
                callee,
                arguments,
                trailing_closure,
                ..
            } => (callee.as_ref(), arguments, trailing_closure.as_ref()),
            _ => return,
        };
        let mut callee = callee;
        while let ExpressionKind::Parenthesized(inner) = &callee.kind {
            callee = inner;
        }
        if let Some(InitializationValue::Constructor(class)) = callable {
            self.execute_constructor(&class, arguments, trailing_closure.is_some());
            return;
        }
        if let ExpressionKind::Super = &callee.kind {
            if let Some(class) = self
                .current_constructor
                .clone()
                .filter(|class| class.derived)
            {
                self.execute_super_constructor(&class, arguments, trailing_closure.is_some());
            }
            return;
        }
        if let ExpressionKind::Arrow(arrow) = &callee.kind {
            self.execute_callable_body(
                module,
                &arrow.parameters,
                arguments,
                trailing_closure.is_some(),
                arrow.is_async,
                |analyzer| match &arrow.body {
                    ArrowFunctionBody::Expression(value) => {
                        analyzer.check_definite_expression(module, value)
                    }
                    ArrowFunctionBody::Block(body) => {
                        analyzer.execute_scope(module, &body.statements)
                    }
                },
            );
            return;
        }
        let ExpressionKind::Identifier(identifier) = &callee.kind else {
            return;
        };
        let Some(imports) = self.imports_for_name(module, &identifier.name) else {
            return;
        };
        let (target_module, function) = if let Some(import) = imports.named.get(&identifier.name) {
            let Some(function) = self
                .local_function_declaration(import.target, &import.imported)
                .cloned()
            else {
                return;
            };
            (import.target, function)
        } else if let Some(function) = self
            .local_function_declaration(module, &identifier.name)
            .cloned()
        {
            self.check_binding_read(
                module,
                identifier.span,
                &RuntimeBindingKey {
                    module,
                    name: identifier.name.clone(),
                },
            );
            (module, function)
        } else {
            return;
        };
        if function.is_generator {
            return;
        }
        let call_key = (target_module, function.span);
        if self.active_calls.insert(call_key) {
            let caller_scopes = std::mem::take(&mut self.local_scopes);
            let caller_constructor = self.current_constructor.take();
            self.execute_callable_body(
                target_module,
                &function.parameters,
                arguments,
                trailing_closure.is_some(),
                function.is_async,
                |analyzer| {
                    analyzer.execute_scope(target_module, &function.body.statements);
                },
            );
            self.current_constructor = caller_constructor;
            self.local_scopes = caller_scopes;
            self.active_calls.remove(&call_key);
        }
    }

    pub(super) fn execute_callable_body(
        &mut self,
        module: usize,
        parameters: &[Parameter],
        arguments: &[CallArgument],
        has_trailing_closure: bool,
        is_async: bool,
        body: impl FnOnce(&mut Self),
    ) {
        self.execute_callable(is_async, |analyzer| {
            analyzer.execute_parameters(module, parameters, arguments, has_trailing_closure, body);
        });
    }

    pub(super) fn execute_callable(&mut self, is_async: bool, body: impl FnOnce(&mut Self)) {
        let suspensions = self.suspensions;
        let outer_limit = self.call_suspension_limit;
        self.call_suspension_limit = Some(outer_limit.unwrap_or(suspensions));
        let flow = self.execute_path(true, body);
        self.call_suspension_limit = outer_limit;
        self.suspensions = suspensions;
        if !is_async {
            self.flow = flow.replace(InitializationFlow::RETURN, InitializationFlow::NORMAL);
        }
    }

    pub(super) fn execute_parameters(
        &mut self,
        module: usize,
        parameters: &[Parameter],
        arguments: &[CallArgument],
        has_trailing_closure: bool,
        body: impl FnOnce(&mut Self),
    ) {
        let names = parameter_names(parameters).into_iter().collect();
        self.push_scope(names, ModuleRuntimeImports::default());
        for (index, parameter) in parameters.iter().enumerate() {
            let takes_default = match arguments.get(index) {
                Some(CallArgument::Spread(_)) => break,
                Some(CallArgument::Expression(argument)) => matches!(
                    initialization_literal(argument),
                    Some(crate::annotations::ConstantValue::Undefined)
                ),
                None => index != arguments.len() || !has_trailing_closure,
            };
            if let (true, Some(value)) = (takes_default, &parameter.default_value) {
                self.check_definite_expression(module, value);
            }
        }
        body(self);
        self.pop_scope();
    }

    pub(super) fn local_function_declaration(
        &self,
        module: usize,
        name: &str,
    ) -> Option<&FunctionDeclaration> {
        let mut matches = self.modules[module]
            .ast
            .statements
            .iter()
            .filter_map(|statement| {
                let declaration = match &statement.kind {
                    StatementKind::Export(export) => match &export.kind {
                        ExportKind::Declaration(declaration)
                        | ExportKind::DefaultDeclaration(declaration) => declaration.as_ref(),
                        _ => return None,
                    },
                    _ => statement,
                };
                let StatementKind::Function(function) = &declaration.kind else {
                    return None;
                };
                (function.name.name == name).then_some(function)
            });
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }

    pub(super) fn imports_for_name(
        &self,
        module: usize,
        name: &str,
    ) -> Option<&ModuleRuntimeImports> {
        for scope in self.local_scopes.iter().rev() {
            if scope.names.contains(name) {
                return None;
            }
            if scope.imports.namespaces.contains_key(name) || scope.imports.named.contains_key(name)
            {
                return Some(&scope.imports);
            }
        }
        Some(&self.runtime_imports[module])
    }

    pub(super) fn namespace_import_name<'b>(
        &self,
        module: usize,
        expression: &'b Expression,
    ) -> Option<&'b str> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier)
                if self
                    .imports_for_name(module, &identifier.name)
                    .is_some_and(|imports| imports.namespaces.contains_key(&identifier.name)) =>
            {
                Some(&identifier.name)
            }
            ExpressionKind::Parenthesized(inner) => self.namespace_import_name(module, inner),
            _ => None,
        }
    }

    pub(super) fn namespace_member_binding(
        &self,
        module: usize,
        namespace: &str,
        member: &str,
    ) -> Option<RuntimeBindingKey> {
        let target = self
            .imports_for_name(module, namespace)
            .and_then(|imports| imports.namespaces.get(namespace))?;
        self.resolve_export_binding(*target, member, &mut HashSet::new())
    }

    pub(super) fn check_namespace_member(
        &mut self,
        module: usize,
        namespace: &str,
        member: &str,
        span: Span,
    ) -> Option<InitializationValue> {
        let binding = self.namespace_member_binding(module, namespace, member)?;
        self.check_binding_read(module, span, &binding);
        self.binding_values
            .get(&InitializationBinding::Module(binding))
            .cloned()
    }

    pub(super) fn check_identifier_read(
        &mut self,
        module: usize,
        identifier: &Identifier,
        span: Span,
    ) {
        let Some(imports) = self.imports_for_name(module, &identifier.name) else {
            return;
        };
        let Some(import) = imports.named.get(&identifier.name) else {
            if self.call_suspension_limit.is_some() {
                if let Some(binding) =
                    self.resolve_local_value_binding(module, &identifier.name, &mut HashSet::new())
                {
                    self.check_binding_read(module, span, &binding);
                }
            }
            return;
        };
        if self.evaluation_states[module] == ModuleEvaluationState::NotStarted {
            self.check_binding_read(
                module,
                span,
                &RuntimeBindingKey {
                    module: import.target,
                    name: import.imported.clone(),
                },
            );
            return;
        }
        let mut visiting = HashSet::new();
        if let Some(binding) =
            self.resolve_export_binding(import.target, &import.imported, &mut visiting)
        {
            self.check_binding_read(module, span, &binding);
        }
    }

    pub(super) fn check_binding_read(
        &mut self,
        reading_module: usize,
        span: Span,
        binding: &RuntimeBindingKey,
    ) {
        if !self.definite
            || self
                .call_suspension_limit
                .is_some_and(|limit| self.suspensions > limit)
        {
            return;
        }
        let binding_module_state = self.evaluation_states[binding.module];
        if binding_module_state == ModuleEvaluationState::Evaluated {
            return;
        }
        if self.initialized_bindings[binding.module].contains(&binding.name) {
            return;
        }
        // After a possible suspension, DFS order alone cannot prove a TDZ in a
        // pending dependency cycle.
        if binding_module_state == ModuleEvaluationState::VisitingDependencies
            && self.suspensions > 0
        {
            return;
        }
        let path = self.modules[reading_module].path.clone();
        let key = ModuleTdzDiagnosticKey {
            path: path.clone(),
            span,
            binding_module: binding.module,
            binding_name: binding.name.clone(),
        };
        if !self.seen.insert(key) {
            return;
        }
        self.diagnostics.push(ProjectDiagnostic {
            path,
            diagnostic: Diagnostic::error_with_code(
                span,
                "module-tdz",
                format!(
                    "binding `{}` in `{}` is read before it is initialized (temporal dead zone)",
                    binding.name,
                    self.modules[binding.module].path.display()
                ),
            ),
        });
    }

    pub(super) fn resolve_export_binding(
        &self,
        module: usize,
        exported: &str,
        visiting: &mut HashSet<(usize, String)>,
    ) -> Option<RuntimeBindingKey> {
        let visit_key = (module, exported.to_owned());
        if !visiting.insert(visit_key.clone()) {
            return None;
        }
        let resolved = self.resolve_export_binding_inner(module, exported, visiting);
        visiting.remove(&visit_key);
        resolved
    }

    pub(super) fn resolve_export_binding_inner(
        &self,
        module: usize,
        exported: &str,
        visiting: &mut HashSet<(usize, String)>,
    ) -> Option<RuntimeBindingKey> {
        if export_is_macro(&self.exports[module], exported) {
            return None;
        }
        let mut explicit = Vec::new();
        let mut saw_explicit = false;
        let mut star_sources = Vec::new();
        for statement in &self.modules[module].ast.statements {
            let StatementKind::Export(export) = &statement.kind else {
                continue;
            };
            match &export.kind {
                ExportKind::Declaration(declaration) => {
                    if exported == "default" {
                        continue;
                    }
                    let Some((name, _, _)) = declaration_export_names(declaration)
                        .into_iter()
                        .find(|(name, kinds, _)| name == exported && kinds.has_value())
                    else {
                        continue;
                    };
                    saw_explicit = true;
                    explicit.push(RuntimeBindingKey { module, name });
                }
                ExportKind::DefaultDeclaration(declaration) => {
                    if exported != "default" {
                        continue;
                    }
                    saw_explicit = true;
                    if let Some(name) = default_declaration_binding_name(declaration) {
                        explicit.push(RuntimeBindingKey { module, name });
                    }
                }
                ExportKind::DefaultExpression(_) => {
                    if exported != "default" {
                        continue;
                    }
                    saw_explicit = true;
                    explicit.push(RuntimeBindingKey {
                        module,
                        name: "default".to_owned(),
                    });
                }
                ExportKind::Named {
                    is_type_only,
                    specifiers,
                    source,
                } => {
                    for specifier in specifiers {
                        if *is_type_only || specifier.is_type_only {
                            continue;
                        }
                        let exported_name = specifier.exported.as_ref().map_or_else(
                            || module_export_name(&specifier.local),
                            module_export_name,
                        );
                        if exported_name != exported {
                            continue;
                        }
                        saw_explicit = true;
                        let imported = module_export_name(&specifier.local);
                        if let Some(source) = source {
                            let Some(target) = self.dependency_target(module, &source.value) else {
                                continue;
                            };
                            if let Some(binding) =
                                self.resolve_export_binding(target, &imported, visiting)
                            {
                                explicit.push(binding);
                            }
                        } else if let Some(binding) =
                            self.resolve_local_value_binding(module, &imported, visiting)
                        {
                            explicit.push(binding);
                        }
                    }
                }
                ExportKind::All {
                    is_type_only,
                    namespace,
                    source,
                } => {
                    if *is_type_only {
                        continue;
                    }
                    if let Some(namespace) = namespace {
                        if module_export_name(namespace) == exported {
                            saw_explicit = true;
                        }
                    } else {
                        star_sources.push(source.value.as_str());
                    }
                }
            }
        }
        explicit.sort_by(|left, right| {
            left.module
                .cmp(&right.module)
                .then_with(|| left.name.cmp(&right.name))
        });
        explicit.dedup();
        if saw_explicit {
            return match explicit.as_slice() {
                [binding] => Some(binding.clone()),
                _ => None,
            };
        }

        let mut stars = Vec::new();
        for source in star_sources {
            let Some(target) = self.dependency_target(module, source) else {
                continue;
            };
            if let Some(binding) = self.resolve_export_binding(target, exported, visiting) {
                stars.push(binding);
            }
        }
        stars.sort_by(|left, right| {
            left.module
                .cmp(&right.module)
                .then_with(|| left.name.cmp(&right.name))
        });
        stars.dedup();
        match stars.as_slice() {
            [binding] => Some(binding.clone()),
            _ => None,
        }
    }

    pub(super) fn resolve_local_value_binding(
        &self,
        module: usize,
        name: &str,
        visiting: &mut HashSet<(usize, String)>,
    ) -> Option<RuntimeBindingKey> {
        if let Some(import) = self.runtime_imports[module].named.get(name) {
            return self.resolve_export_binding(import.target, &import.imported, visiting);
        }
        if self.runtime_imports[module].namespaces.contains_key(name) {
            return None;
        }
        for statement in &self.modules[module].ast.statements {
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
            if declaration_export_names(declaration)
                .into_iter()
                .any(|(declared, kinds, _)| declared == name && kinds.has_value())
            {
                return Some(RuntimeBindingKey {
                    module,
                    name: name.to_owned(),
                });
            }
        }
        None
    }
}

pub(super) fn statements_contain_top_level_await(statements: &[Statement]) -> bool {
    statements.iter().any(statement_contains_top_level_await)
}

pub(super) fn definite_boolean(expression: &Expression) -> Option<bool> {
    match &expression.kind {
        ExpressionKind::BooleanLiteral(value) => Some(*value),
        ExpressionKind::Parenthesized(inner) => definite_boolean(inner),
        ExpressionKind::Unary {
            operator: UnaryOperator::Not,
            operand,
        } => definite_boolean(operand).map(|value| !value),
        _ => None,
    }
}

pub(super) fn initialization_literal(
    expression: &Expression,
) -> Option<crate::annotations::ConstantValue> {
    use crate::annotations::{parse_float_literal, parse_int_literal, ConstantValue};

    match &expression.kind {
        ExpressionKind::IntLiteral(text) => parse_int_literal(text).map(ConstantValue::Int),
        ExpressionKind::FloatLiteral(text) => parse_float_literal(text).map(ConstantValue::Float),
        ExpressionKind::StringLiteral(string) => {
            Some(ConstantValue::String(string.value.as_str().into()))
        }
        ExpressionKind::NullLiteral => Some(ConstantValue::Null),
        ExpressionKind::UndefinedLiteral => Some(ConstantValue::Undefined),
        ExpressionKind::Parenthesized(inner) => initialization_literal(inner),
        ExpressionKind::Unary {
            operator: UnaryOperator::Negate,
            operand,
        } => {
            if let ExpressionKind::IntLiteral(text) = &operand.kind {
                return parse_int_literal(&format!("-{text}")).map(ConstantValue::Int);
            }
            match initialization_literal(operand)? {
                ConstantValue::Int(number) => number.checked_neg().map(ConstantValue::Int),
                ConstantValue::Float(number) => Some(ConstantValue::Float(-number)),
                _ => None,
            }
        }
        _ => definite_boolean(expression).map(ConstantValue::Boolean),
    }
}

pub(super) fn definite_pattern_match(
    pattern: &Pattern,
    subject: Option<&crate::annotations::ConstantValue>,
) -> Option<bool> {
    use crate::annotations::{
        constant_matches_pattern_literal, parse_float_literal, parse_int_literal,
    };

    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Binding(_) => Some(true),
        PatternKind::Literal(literal) => {
            let comparable = match literal {
                PatternLiteral::Int(text) => parse_int_literal(text).is_some(),
                PatternLiteral::Float(text) => parse_float_literal(text).is_some(),
                _ => true,
            };
            comparable.then_some(constant_matches_pattern_literal(subject?, literal))
        }
        PatternKind::Or(alternatives) => {
            let mut result = Some(false);
            for alternative in alternatives {
                match definite_pattern_match(alternative, subject) {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => result = None,
                }
            }
            result
        }
        _ => None,
    }
}

pub(super) fn statement_contains_top_level_await(statement: &Statement) -> bool {
    match &statement.kind {
        StatementKind::Import(_)
        | StatementKind::Interface(_)
        | StatementKind::TypeAlias(_)
        | StatementKind::Annotation(_)
        | StatementKind::Macro(_)
        | StatementKind::DeclareGlobal(_)
        | StatementKind::Function(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Empty => false,
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(declaration) | ExportKind::DefaultDeclaration(declaration) => {
                statement_contains_top_level_await(declaration)
            }
            ExportKind::DefaultExpression(expression) => {
                expression_contains_top_level_await(expression)
            }
            ExportKind::Named { .. } | ExportKind::All { .. } => false,
        },
        StatementKind::Class(class) => {
            class_contains_top_level_await(class.extends.as_ref(), &class.members)
        }
        StatementKind::Enum(enum_declaration) => enum_declaration
            .members
            .iter()
            .filter_map(|member| member.initializer.as_ref())
            .any(expression_contains_top_level_await),
        StatementKind::Namespace(namespace) => statements_contain_top_level_await(&namespace.body),
        StatementKind::Variable(variable) => variable.declarations.iter().any(|declaration| {
            declaration
                .initializer
                .as_ref()
                .is_some_and(expression_contains_top_level_await)
                || binding_pattern_contains_top_level_await(&declaration.pattern)
        }),
        StatementKind::Return(return_statement) => return_statement
            .argument
            .as_ref()
            .is_some_and(expression_contains_top_level_await),
        StatementKind::If(if_statement) => {
            expression_contains_top_level_await(&if_statement.condition)
                || statement_contains_top_level_await(&if_statement.then_branch)
                || if_statement
                    .else_branch
                    .as_deref()
                    .is_some_and(statement_contains_top_level_await)
        }
        StatementKind::While(while_statement) => {
            expression_contains_top_level_await(&while_statement.condition)
                || statement_contains_top_level_await(&while_statement.body)
        }
        StatementKind::DoWhile(do_while) => {
            statement_contains_top_level_await(&do_while.body)
                || expression_contains_top_level_await(&do_while.condition)
        }
        StatementKind::For(for_statement) => {
            for_statement
                .initializer
                .as_ref()
                .is_some_and(for_initializer_contains_top_level_await)
                || for_statement
                    .condition
                    .as_ref()
                    .is_some_and(expression_contains_top_level_await)
                || for_statement
                    .update
                    .as_ref()
                    .is_some_and(expression_contains_top_level_await)
                || statement_contains_top_level_await(&for_statement.body)
        }
        StatementKind::ForIn(for_in) => {
            for_each_binding_contains_top_level_await(&for_in.binding)
                || expression_contains_top_level_await(&for_in.expression)
                || statement_contains_top_level_await(&for_in.body)
        }
        StatementKind::ForOf(for_of) => {
            for_of.is_await
                || for_each_binding_contains_top_level_await(&for_of.binding)
                || expression_contains_top_level_await(&for_of.expression)
                || statement_contains_top_level_await(&for_of.body)
        }
        StatementKind::Try(try_statement) => {
            statements_contain_top_level_await(&try_statement.body.statements)
                || try_statement.catch_clauses.iter().any(|catch| {
                    catch
                        .parameter
                        .as_ref()
                        .and_then(|parameter| parameter.guard.as_ref())
                        .is_some_and(expression_contains_top_level_await)
                        || statements_contain_top_level_await(&catch.body.statements)
                })
                || try_statement
                    .finally_body
                    .as_ref()
                    .is_some_and(|body| statements_contain_top_level_await(&body.statements))
        }
        StatementKind::Using(using_statement) => {
            using_statement.is_await
                || using_statement.declarations.iter().any(|declaration| {
                    expression_contains_top_level_await(&declaration.initializer)
                })
        }
        StatementKind::Block(block) => statements_contain_top_level_await(&block.statements),
        StatementKind::Expression(expression) => {
            expression_contains_top_level_await(&expression.expression)
        }
    }
}

pub(super) fn for_initializer_contains_top_level_await(initializer: &ForInitializer) -> bool {
    match initializer {
        ForInitializer::Variable(variable) => variable.declarations.iter().any(|declaration| {
            declaration
                .initializer
                .as_ref()
                .is_some_and(expression_contains_top_level_await)
                || binding_pattern_contains_top_level_await(&declaration.pattern)
        }),
        ForInitializer::Expression(expression) => expression_contains_top_level_await(expression),
    }
}

pub(super) fn for_each_binding_contains_top_level_await(binding: &ForEachBinding) -> bool {
    match binding {
        ForEachBinding::Variable(variable) => variable
            .declarations
            .iter()
            .any(|declaration| binding_pattern_contains_top_level_await(&declaration.pattern)),
        ForEachBinding::Expression(expression) => expression_contains_top_level_await(expression),
    }
}

pub(super) fn binding_pattern_contains_top_level_await(pattern: &BindingPattern) -> bool {
    match pattern {
        BindingPattern::Identifier(_) => false,
        BindingPattern::Array(array) => array.elements.iter().any(|element| match element {
            ArrayBindingElement::Binding {
                pattern,
                default_value,
                ..
            } => {
                default_value
                    .as_ref()
                    .is_some_and(expression_contains_top_level_await)
                    || binding_pattern_contains_top_level_await(pattern)
            }
            ArrayBindingElement::Hole(_) => false,
            ArrayBindingElement::Rest(rest) => {
                binding_pattern_contains_top_level_await(&rest.pattern)
            }
        }),
    }
}

pub(super) fn class_contains_top_level_await(
    heritage: Option<&ClassHeritage>,
    members: &[ClassMember],
) -> bool {
    heritage.is_some_and(|heritage| match heritage {
        ClassHeritage::Type(_) => false,
        ClassHeritage::Expression(expression) => expression_contains_top_level_await(expression),
    }) || members.iter().any(|member| {
        member
            .kind
            .computed_name()
            .is_some_and(expression_contains_top_level_await)
            || match &member.kind {
                ClassMemberKind::Field(field) => {
                    field.modifiers.is_static
                        && field
                            .initializer
                            .as_ref()
                            .is_some_and(expression_contains_top_level_await)
                }
                ClassMemberKind::StaticBlock(block) => {
                    statements_contain_top_level_await(&block.body.statements)
                }
                ClassMemberKind::Method(_)
                | ClassMemberKind::Getter(_)
                | ClassMemberKind::Setter(_)
                | ClassMemberKind::Constructor(_)
                | ClassMemberKind::IndexSignature(_) => false,
            }
    })
}

pub(super) fn expression_contains_top_level_await(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Await(_) => true,
        ExpressionKind::Identifier(_)
        | ExpressionKind::IntLiteral(_)
        | ExpressionKind::FloatLiteral(_)
        | ExpressionKind::StringLiteral(_)
        | ExpressionKind::BooleanLiteral(_)
        | ExpressionKind::NullLiteral
        | ExpressionKind::UndefinedLiteral
        | ExpressionKind::This
        | ExpressionKind::Super => false,
        ExpressionKind::ArrayLiteral(elements) => elements.iter().any(|element| match element {
            ArrayElement::Expression(expression) => expression_contains_top_level_await(expression),
            ArrayElement::Spread(spread) => expression_contains_top_level_await(&spread.argument),
            ArrayElement::Hole => false,
        }),
        ExpressionKind::Parenthesized(inner) => expression_contains_top_level_await(inner),
        ExpressionKind::Unary { operand, .. } | ExpressionKind::Update { operand, .. } => {
            expression_contains_top_level_await(operand)
        }
        ExpressionKind::Binary { left, right, .. } => {
            expression_contains_top_level_await(left) || expression_contains_top_level_await(right)
        }
        ExpressionKind::InstanceOf { value, .. } => expression_contains_top_level_await(value),
        ExpressionKind::Conditional {
            condition,
            when_true,
            when_false,
        } => {
            expression_contains_top_level_await(condition)
                || expression_contains_top_level_await(when_true)
                || expression_contains_top_level_await(when_false)
        }
        ExpressionKind::Assignment { target, value, .. } => {
            expression_contains_top_level_await(target)
                || expression_contains_top_level_await(value)
        }
        ExpressionKind::Call {
            callee, arguments, ..
        }
        | ExpressionKind::New {
            callee, arguments, ..
        } => {
            expression_contains_top_level_await(callee)
                || arguments.iter().any(|argument| match argument {
                    CallArgument::Expression(expression) => {
                        expression_contains_top_level_await(expression)
                    }
                    CallArgument::Spread(spread) => {
                        expression_contains_top_level_await(&spread.argument)
                    }
                })
        }
        ExpressionKind::Member { object, .. } => expression_contains_top_level_await(object),
        ExpressionKind::Index { object, index, .. } => {
            expression_contains_top_level_await(object)
                || expression_contains_top_level_await(index)
        }
        ExpressionKind::Yield(yield_expression) => yield_expression
            .argument
            .as_deref()
            .is_some_and(expression_contains_top_level_await),
        ExpressionKind::Arrow(_) | ExpressionKind::Function(_) => false,
        ExpressionKind::Class(class) => {
            class_contains_top_level_await(class.extends.as_ref(), &class.members)
        }
        ExpressionKind::Import(import) => expression_contains_top_level_await(&import.argument),
        ExpressionKind::As { expression, .. } => expression_contains_top_level_await(expression),
        ExpressionKind::Match(match_expression) => {
            expression_contains_top_level_await(&match_expression.subject)
                || match_expression.arms.iter().any(|arm| {
                    arm.guard
                        .as_ref()
                        .is_some_and(expression_contains_top_level_await)
                        || match &arm.body {
                            MatchArmBody::Expression(expression) => {
                                expression_contains_top_level_await(expression)
                            }
                            MatchArmBody::Block(block) => {
                                statements_contain_top_level_await(&block.statements)
                            }
                        }
                })
        }
        ExpressionKind::Template(template) => template
            .expressions
            .iter()
            .any(expression_contains_top_level_await),
        ExpressionKind::Quote(_) | ExpressionKind::Annotation(_) => false,
    }
}

pub(super) fn default_declaration_binding_name(statement: &Statement) -> Option<String> {
    match &statement.kind {
        StatementKind::Function(function) => Some(if function.name.name.is_empty() {
            "default".to_owned()
        } else {
            function.name.name.clone()
        }),
        StatementKind::Class(class) => Some(if class.name.name.is_empty() {
            "default".to_owned()
        } else {
            class.name.name.clone()
        }),
        StatementKind::Enum(enum_declaration) => Some(enum_declaration.name.name.clone()),
        StatementKind::Variable(variable) => variable
            .declarations
            .iter()
            .flat_map(|declaration| binding_names(&declaration.pattern))
            .next()
            .map(|(name, _)| name),
        _ => None,
    }
}
