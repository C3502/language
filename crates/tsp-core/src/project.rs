use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use crate::target::CompilationTarget;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSource {
    pub path: PathBuf,
    pub source: String,
}

impl ProjectSource {
    pub fn new(path: impl Into<PathBuf>, source: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            source: source.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectDiagnostic {
    pub path: PathBuf,
    pub diagnostic: Diagnostic,
}

#[derive(Debug, Clone)]
pub struct ProjectParseFailure {
    pub path: PathBuf,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleDependencyKind {
    Static,
    TypeOnly,
    TypeQuery,
    Dynamic,
}

impl ModuleDependencyKind {
    pub fn is_static(self) -> bool {
        matches!(self, Self::Static | Self::TypeOnly | Self::TypeQuery)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleDependencyTarget {
    Project(PathBuf),
    StandardLibrary,
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleDependency {
    pub specifier: String,
    pub span: Span,
    pub kind: ModuleDependencyKind,
    pub target: ModuleDependencyTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleNamespaceImport {
    pub local: String,
    pub specifier: String,
    pub span: Span,
    pub type_only: bool,
    pub target: ModuleDependencyTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleExportOrigin {
    pub module: PathBuf,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleExport {
    pub name: String,
    pub kinds: ExportKinds,
    pub origins: Vec<ModuleExportOrigin>,
    pub ambiguous: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalInterfaceExtension {
    pub module: PathBuf,
    pub span: Span,
    pub interface: InterfaceDeclaration,
}

impl GlobalInterfaceExtension {
    pub fn name(&self) -> &str {
        &self.interface.name.name
    }

    pub fn has_default_implementation(&self) -> bool {
        self.interface.members.iter().any(|member| {
            matches!(
                &member.kind,
                InterfaceMemberKind::Method(method)
                    | InterfaceMemberKind::Getter(method)
                    | InterfaceMemberKind::Setter(method)
                    if method.body.is_some()
            )
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalExtensionConflict {
    pub module: PathBuf,
    pub interface: String,
    pub member: String,
    pub first: Span,
    pub second: Span,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct ProjectModuleNode {
    pub path: PathBuf,
    pub ast: SourceFile,
    pub static_dependencies: Vec<ModuleDependency>,
    pub dynamic_dependencies: Vec<ModuleDependency>,
    pub namespace_imports: Vec<ModuleNamespaceImport>,
    pub exports: Vec<ModuleExport>,
}

impl ProjectModuleNode {
    pub fn export(&self, name: &str) -> Option<&ModuleExport> {
        self.exports.iter().find(|export| export.name == name)
    }

    pub fn static_dependency_paths(&self) -> impl Iterator<Item = &Path> {
        self.static_dependencies
            .iter()
            .filter_map(|dependency| match &dependency.target {
                ModuleDependencyTarget::Project(path) => Some(path.as_path()),
                ModuleDependencyTarget::StandardLibrary | ModuleDependencyTarget::Unresolved => {
                    None
                }
            })
    }

    pub fn dynamic_dependency_paths(&self) -> impl Iterator<Item = &Path> {
        self.dynamic_dependencies
            .iter()
            .filter_map(|dependency| match &dependency.target {
                ModuleDependencyTarget::Project(path) => Some(path.as_path()),
                ModuleDependencyTarget::StandardLibrary | ModuleDependencyTarget::Unresolved => {
                    None
                }
            })
    }
}

#[derive(Debug, Clone)]
pub struct ProjectModuleGraph {
    modules: Vec<ProjectModuleNode>,
    diagnostics: Vec<ProjectDiagnostic>,
    parse_failures: Vec<ProjectParseFailure>,
    global_extensions: Vec<GlobalInterfaceExtension>,
    global_extension_conflicts: Vec<GlobalExtensionConflict>,
}

impl ProjectModuleGraph {
    pub fn modules(&self) -> &[ProjectModuleNode] {
        &self.modules
    }

    pub fn module(&self, path: impl AsRef<Path>) -> Option<&ProjectModuleNode> {
        let path = normalize_path(path.as_ref());
        self.modules.iter().find(|module| module.path == path)
    }

    pub fn diagnostics(&self) -> &[ProjectDiagnostic] {
        &self.diagnostics
    }

    pub fn into_diagnostics(self) -> Vec<ProjectDiagnostic> {
        self.diagnostics
    }

    pub fn parse_failures(&self) -> &[ProjectParseFailure] {
        &self.parse_failures
    }

    pub fn global_extensions(&self) -> &[GlobalInterfaceExtension] {
        &self.global_extensions
    }

    pub fn global_extensions_for(
        &self,
        module: impl AsRef<Path>,
    ) -> Vec<&GlobalInterfaceExtension> {
        let module = normalize_path(module.as_ref());
        self.global_extensions
            .iter()
            .filter(|extension| extension.module == module)
            .collect()
    }

    pub fn global_extension_conflicts(&self) -> &[GlobalExtensionConflict] {
        &self.global_extension_conflicts
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExportKinds {
    value: bool,
    ty: bool,
}

impl ExportKinds {
    pub const VALUE: Self = Self {
        value: true,
        ty: false,
    };
    pub const TYPE: Self = Self {
        value: false,
        ty: true,
    };
    pub const BOTH: Self = Self {
        value: true,
        ty: true,
    };

    pub fn has_value(self) -> bool {
        self.value
    }

    pub fn has_type(self) -> bool {
        self.ty
    }

    pub fn is_empty(self) -> bool {
        !self.value && !self.ty
    }

    pub fn type_only(self) -> Self {
        Self {
            value: false,
            ty: self.ty,
        }
    }

    pub fn merge(self, other: Self) -> Self {
        Self {
            value: self.value || other.value,
            ty: self.ty || other.ty,
        }
    }
}

#[derive(Debug, Clone)]
struct ExportEntry {
    kinds: ExportKinds,
    identity: ExportIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ExportIdentity {
    module: PathBuf,
    span: Span,
}

#[derive(Debug, Clone)]
struct Reexport {
    source: String,
    imported: String,
    exported: String,
    type_only: bool,
    span: Span,
}

#[derive(Debug, Clone)]
struct StarExport {
    source: String,
    type_only: bool,
    span: Span,
}

#[derive(Debug, Clone)]
struct NamespaceReexport {
    source: String,
    exported: String,
    span: Span,
    type_only: bool,
}

#[derive(Debug, Clone)]
struct ExportMatch {
    kinds: ExportKinds,
    identity: ExportIdentity,
}

#[derive(Debug, Clone)]
enum ExportLookup {
    Found(ExportMatch),
    Ambiguous(Vec<ExportIdentity>),
    Missing,
}

#[derive(Debug, Clone, Default)]
struct ModuleIndex {
    direct: HashMap<String, Vec<ExportEntry>>,
    reexports: Vec<Reexport>,
    star_exports: Vec<StarExport>,
    namespace_reexports: Vec<NamespaceReexport>,
    local_kinds: HashMap<String, ExportKinds>,
    imports: Vec<ImportDeclaration>,
}

#[derive(Debug)]
struct ProjectModule {
    path: PathBuf,
    index: ModuleIndex,
    file: SourceFile,
}

#[derive(Debug, Clone)]
struct NamespaceImportBinding {
    target: usize,
    has_value: bool,
}

#[derive(Debug, Clone, Default)]
struct ModuleDependencies {
    static_dependencies: Vec<ModuleDependency>,
    dynamic_dependencies: Vec<ModuleDependency>,
}

pub fn check_modules(sources: &[ProjectSource]) -> Vec<ProjectDiagnostic> {
    check_modules_with_target(sources, CompilationTarget::default())
}

pub fn check_modules_with_target(
    sources: &[ProjectSource],
    target: CompilationTarget,
) -> Vec<ProjectDiagnostic> {
    build_module_graph_with_target(sources, target).into_diagnostics()
}

pub fn build_module_graph(sources: &[ProjectSource]) -> ProjectModuleGraph {
    build_module_graph_with_target(sources, CompilationTarget::default())
}

pub fn build_module_graph_with_target(
    sources: &[ProjectSource],
    target: CompilationTarget,
) -> ProjectModuleGraph {
    let mut modules = Vec::new();
    let mut by_path = HashMap::new();
    let mut parse_failures = Vec::new();

    for source in sources {
        let file = match crate::parse_syntax(&source.source) {
            Ok(file) => file,
            Err(diagnostics) => {
                parse_failures.push(ProjectParseFailure {
                    path: normalize_path(&source.path),
                    diagnostics,
                });
                continue;
            }
        };
        let filtered = crate::target::filter_source_file(&file, target);
        let path = normalize_path(&source.path);
        let index = build_module_index(&filtered.source_file, &path);
        by_path.insert(path.clone(), modules.len());
        modules.push(ProjectModule {
            path,
            index,
            file: filtered.source_file,
        });
    }

    let mut diagnostics = Vec::new();
    let mut resolver = ModuleResolver {
        modules: &modules,
        by_path: &by_path,
        diagnostics: &mut diagnostics,
        export_cache: HashMap::new(),
        namespace_imports: HashMap::new(),
        public_namespace_imports: HashMap::new(),
        dependencies: HashMap::new(),
        source_cache: HashMap::new(),
    };
    for module in &modules {
        resolver.check_imports(module);
        resolver.check_reexports(module);
        resolver.collect_static_dependencies(module);
        resolver.check_module_expressions(module);
    }
    let dependencies = std::mem::take(&mut resolver.dependencies);
    let public_namespace_imports = std::mem::take(&mut resolver.public_namespace_imports);
    drop(resolver);

    let exports = compute_namespace_exports(&modules, &by_path);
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
                exports: exports.get(module_index).cloned().unwrap_or_default(),
            }
        })
        .collect::<Vec<_>>();
    let (global_extensions, global_extension_conflicts) =
        collect_global_extensions(&modules, &mut diagnostics);

    ProjectModuleGraph {
        modules,
        diagnostics,
        parse_failures,
        global_extensions,
        global_extension_conflicts,
    }
}

pub fn normalize_project_path(path: &Path) -> PathBuf {
    normalize_path(path)
}

struct ModuleResolver<'a> {
    modules: &'a [ProjectModule],
    by_path: &'a HashMap<PathBuf, usize>,
    diagnostics: &'a mut Vec<ProjectDiagnostic>,
    export_cache: HashMap<(PathBuf, String, bool), ExportLookup>,
    namespace_imports: HashMap<PathBuf, HashMap<String, NamespaceImportBinding>>,
    public_namespace_imports: HashMap<PathBuf, Vec<ModuleNamespaceImport>>,
    dependencies: HashMap<PathBuf, ModuleDependencies>,
    source_cache: HashMap<(PathBuf, String, Span), ModuleDependencyTarget>,
}

impl ModuleResolver<'_> {
    fn check_imports(&mut self, module: &ProjectModule) {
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

    fn check_reexports(&mut self, module: &ProjectModule) {
        for reexport in &module.index.reexports {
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
        for star in &module.index.star_exports {
            self.resolve_source(module, &star.source, star.span);
        }
        for namespace in &module.index.namespace_reexports {
            self.resolve_source(module, &namespace.source, namespace.span);
        }
    }

    fn collect_static_dependencies(&mut self, module: &ProjectModule) {
        for import in &module.index.imports {
            let target = self.resolve_dependency(module, &import.source.value, import.source.span);
            self.record_static_dependency(
                module,
                &import.source.value,
                import.source.span,
                if import_is_type_only(import) {
                    ModuleDependencyKind::TypeOnly
                } else {
                    ModuleDependencyKind::Static
                },
                target,
            );
        }
        for reexport in &module.index.reexports {
            let target = self.resolve_dependency(module, &reexport.source, reexport.span);
            self.record_static_dependency(
                module,
                &reexport.source,
                reexport.span,
                if reexport.type_only {
                    ModuleDependencyKind::TypeOnly
                } else {
                    ModuleDependencyKind::Static
                },
                target,
            );
        }
        for star in &module.index.star_exports {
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
        for namespace in &module.index.namespace_reexports {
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

    fn record_static_dependency(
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

    fn record_dynamic_dependency(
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

    fn target_index(&self, target: &ModuleDependencyTarget) -> Option<usize> {
        let ModuleDependencyTarget::Project(path) = target else {
            return None;
        };
        self.by_path.get(path).copied()
    }

    fn check_module_expressions(&mut self, module: &ProjectModule) {
        let bindings = self
            .namespace_imports
            .get(&module.path)
            .cloned()
            .unwrap_or_default();
        let file = module.file.clone();
        self.visit_statements(module, &file.statements, &bindings);
    }

    fn check_namespace_member(
        &mut self,
        from: &ProjectModule,
        binding: &NamespaceImportBinding,
        local: &str,
        member: &str,
        type_only: bool,
        span: Span,
    ) -> bool {
        let target_path = self.modules[binding.target].path.clone();
        match self.lookup_export(binding.target, member, type_only, &mut HashSet::new()) {
            ExportLookup::Found(found) => {
                let available = if type_only {
                    found.kinds.has_type()
                } else {
                    found.kinds.has_value()
                };
                if available {
                    if !type_only && !binding.has_value {
                        self.diagnostics.push(ProjectDiagnostic {
                            path: from.path.clone(),
                            diagnostic: Diagnostic::error_with_code(
                                span,
                                "module-export-kind",
                                format!(
                                    "namespace import `{local}` is type-only and cannot access `{member}` as a value"
                                ),
                            ),
                        });
                        return false;
                    }
                    return true;
                }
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

    fn check_namespace_path(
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

    fn namespace_path_is_readonly(
        &mut self,
        _module: &ProjectModule,
        binding: &NamespaceImportBinding,
        path: &[String],
    ) -> bool {
        if path.is_empty() {
            return false;
        }
        let mut target = binding.target;
        for (index, member) in path.iter().enumerate() {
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

    fn visit_statements(
        &mut self,
        module: &ProjectModule,
        statements: &[Statement],
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        for statement in statements {
            self.visit_statement(module, statement, bindings);
        }
    }

    fn visit_statement(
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
                self.visit_parameters(module, &function.parameters, bindings);
                if let Some(return_type) = &function.return_type {
                    self.visit_type_node(module, return_type, bindings);
                }
                self.visit_block(module, &function.body, bindings);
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
                    for argument in &member.type_arguments {
                        self.visit_type_node(module, argument, bindings);
                    }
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
                if let Some(type_computation) = &interface.type_computation {
                    self.visit_type_computation(module, type_computation, bindings);
                }
            }
            StatementKind::TypeAlias(type_alias) => {
                self.visit_annotations(module, &type_alias.annotations, bindings);
                self.visit_type_parameters(module, &type_alias.type_parameters, bindings);
                self.visit_type_node(module, &type_alias.type_node, bindings);
            }
            StatementKind::Namespace(namespace) => {
                self.visit_annotations(module, &namespace.annotations, bindings);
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
            }
            StatementKind::ForIn(for_in) => {
                self.visit_for_each_binding(module, &for_in.binding, bindings);
                self.visit_expression(module, &for_in.expression, bindings, false);
                self.visit_statement(module, &for_in.body, bindings);
            }
            StatementKind::ForOf(for_of) => {
                self.visit_for_each_binding(module, &for_of.binding, bindings);
                self.visit_expression(module, &for_of.expression, bindings, false);
                self.visit_statement(module, &for_of.body, bindings);
            }
            StatementKind::Try(try_statement) => {
                self.visit_block(module, &try_statement.body, bindings);
                for catch in &try_statement.catch_clauses {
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

    fn visit_for_each_binding(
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
                self.visit_expression(module, expression, bindings, false);
            }
        }
    }

    fn visit_block(
        &mut self,
        module: &ProjectModule,
        block: &BlockStatement,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        self.visit_statements(module, &block.statements, bindings);
    }

    fn visit_parameters(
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

    fn visit_binding_pattern(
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

    fn visit_annotations(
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

    fn check_namespace_entity_name(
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

    fn visit_type_parameters(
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

    fn visit_class_member(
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
                self.visit_parameters(module, &method.parameters, bindings);
                if let Some(return_type) = &method.return_type {
                    self.visit_type_node(module, return_type, bindings);
                }
                self.visit_block(module, &method.body, bindings);
            }
            ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                self.visit_member_name(module, &accessor.name, bindings);
                self.visit_parameters(module, &accessor.parameters, bindings);
                if let Some(return_type) = &accessor.return_type {
                    self.visit_type_node(module, return_type, bindings);
                }
                if let Some(body) = &accessor.body {
                    self.visit_block(module, body, bindings);
                }
            }
            ClassMemberKind::Constructor(constructor) => {
                self.visit_type_parameters(module, &constructor.type_parameters, bindings);
                self.visit_parameters(module, &constructor.parameters, bindings);
                self.visit_block(module, &constructor.body, bindings);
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

    fn visit_interface_member(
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
            InterfaceMemberKind::Return(return_type) => {
                self.visit_type_node(module, &return_type.type_node, bindings);
            }
            InterfaceMemberKind::TypeAlias(type_alias) => {
                self.visit_type_parameters(module, &type_alias.type_parameters, bindings);
                self.visit_type_node(module, &type_alias.type_node, bindings);
            }
        }
    }

    fn visit_type_computation(
        &mut self,
        module: &ProjectModule,
        computation: &TypeComputationBlock,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        for statement in &computation.statements {
            self.visit_type_computation_statement(module, statement, bindings);
        }
    }

    fn visit_type_computation_statement(
        &mut self,
        module: &ProjectModule,
        statement: &TypeComputationStatement,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        match statement {
            TypeComputationStatement::TypeAlias(type_alias) => {
                self.visit_type_parameters(module, &type_alias.type_parameters, bindings);
                self.visit_type_node(module, &type_alias.type_node, bindings);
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

    fn visit_member_name(
        &mut self,
        module: &ProjectModule,
        name: &MemberName,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        if let MemberName::Computed(expression) = name {
            self.visit_expression(module, expression, bindings, false);
        }
    }

    fn visit_pattern(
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
            | PatternKind::SpecialConstant(_) => {}
        }
    }

    fn visit_type_node(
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
            TypeNodeKind::Tuple(elements) => {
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

    fn visit_type_member(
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

    fn visit_type_match_block(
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

    fn visit_expression(
        &mut self,
        module: &ProjectModule,
        expression: &Expression,
        bindings: &HashMap<String, NamespaceImportBinding>,
        assignment_target: bool,
    ) {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                if let Some(binding) = bindings.get(&identifier.name) {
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
                if let Some((root, path)) = namespace_path(expression, bindings) {
                    let binding = &bindings[&root];
                    let valid = self.check_namespace_path(
                        module,
                        binding,
                        &root,
                        &path,
                        false,
                        property.span,
                    );
                    if valid
                        && assignment_target
                        && self.namespace_path_is_readonly(module, binding, &path)
                    {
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
                if let Some((root, path)) = namespace_path(expression, bindings) {
                    let binding = &bindings[&root];
                    let span = index.span;
                    let valid =
                        self.check_namespace_path(module, binding, &root, &path, false, span);
                    if valid
                        && assignment_target
                        && self.namespace_path_is_readonly(module, binding, &path)
                    {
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
                    self.visit_expression(module, index, bindings, false);
                }
            }
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            self.visit_expression(module, expression, bindings, false);
                        }
                        ArrayElement::Spread(spread) => {
                            self.visit_expression(module, &spread.argument, bindings, false);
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
                self.visit_parameters(module, &function.parameters, bindings);
                if let Some(return_type) = &function.return_type {
                    self.visit_type_node(module, return_type, bindings);
                }
                self.visit_block(module, &function.body, bindings);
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
                if let ExpressionKind::StringLiteral(specifier) = &import.argument.kind {
                    let target = self.resolve_dependency(module, &specifier.value, import.span);
                    self.record_dynamic_dependency(module, &specifier.value, import.span, target);
                } else {
                    self.diagnostics.push(ProjectDiagnostic {
                        path: module.path.clone(),
                        diagnostic: Diagnostic::error_with_code(
                            import.span,
                            "unsupported-dynamic-import-path",
                            "dynamic import paths must be string literals that are statically determinable",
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
            | ExpressionKind::NumberLiteral(_)
            | ExpressionKind::BigIntLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral => {}
        }
    }

    fn visit_call_arguments(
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

    fn visit_arrow(
        &mut self,
        module: &ProjectModule,
        arrow: &ArrowFunctionExpression,
        bindings: &HashMap<String, NamespaceImportBinding>,
    ) {
        self.visit_type_parameters(module, &arrow.type_parameters, bindings);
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
    }

    fn resolve_source(
        &mut self,
        module: &ProjectModule,
        specifier: &str,
        span: Span,
    ) -> Option<usize> {
        let target = self.resolve_dependency(module, specifier, span);
        self.target_index(&target)
    }

    fn resolve_dependency(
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
        let candidates = module_candidates(&module.path, specifier);
        let mut matches = candidates
            .iter()
            .filter_map(|candidate| self.by_path.get(candidate).copied())
            .collect::<Vec<_>>();
        matches.sort_unstable();
        matches.dedup();
        if matches.len() == 1 {
            let target = ModuleDependencyTarget::Project(self.modules[matches[0]].path.clone());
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

    fn require_export(
        &mut self,
        from: &ProjectModule,
        target: usize,
        name: &str,
        type_only: bool,
        span: Span,
        subject: &str,
    ) {
        let target_path = self.modules[target].path.clone();
        match self.lookup_export(target, name, type_only, &mut HashSet::new()) {
            ExportLookup::Found(found) => {
                let available = if type_only {
                    found.kinds.has_type()
                } else {
                    found.kinds.has_value()
                };
                if available {
                    return;
                }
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

    fn lookup_export(
        &mut self,
        module_index: usize,
        name: &str,
        type_only: bool,
        visiting: &mut HashSet<(usize, String, bool)>,
    ) -> ExportLookup {
        let module = &self.modules[module_index];
        let key = (module.path.clone(), name.to_owned(), type_only);
        if let Some(cached) = self.export_cache.get(&key) {
            return cached.clone();
        }
        if !visiting.insert((module_index, name.to_owned(), type_only)) {
            return ExportLookup::Missing;
        }

        let result = if let Some(entries) = module.index.direct.get(name).cloned() {
            let relevant = entries
                .iter()
                .filter(|entry| {
                    if type_only {
                        entry.kinds.has_type()
                    } else {
                        entry.kinds.has_value()
                    }
                })
                .collect::<Vec<_>>();
            match relevant.as_slice() {
                [entry] => ExportLookup::Found(ExportMatch {
                    kinds: entry.kinds,
                    identity: entry.identity.clone(),
                }),
                [] => ExportLookup::Found(ExportMatch {
                    kinds: entries[0].kinds,
                    identity: entries[0].identity.clone(),
                }),
                _ => ExportLookup::Ambiguous(
                    relevant
                        .into_iter()
                        .map(|entry| entry.identity.clone())
                        .collect(),
                ),
            }
        } else if let Some(reexport) = module
            .index
            .reexports
            .iter()
            .find(|reexport| reexport.exported == name)
            .cloned()
        {
            let target = self.resolve_source(module, &reexport.source, reexport.span);
            target
                .map(|target| {
                    let result = self.lookup_export(
                        target,
                        &reexport.imported,
                        reexport.type_only || type_only,
                        visiting,
                    );
                    match result {
                        ExportLookup::Found(mut found) => {
                            if reexport.type_only {
                                found.kinds = found.kinds.type_only();
                            }
                            ExportLookup::Found(found)
                        }
                        other => other,
                    }
                })
                .unwrap_or(ExportLookup::Missing)
        } else if name == "default" {
            ExportLookup::Missing
        } else {
            let stars = module.index.star_exports.clone();
            let mut candidates = Vec::<ExportMatch>::new();
            let mut ambiguous = Vec::<ExportIdentity>::new();
            for star in stars {
                let Some(target) = self.resolve_source(module, &star.source, star.span) else {
                    continue;
                };
                match self.lookup_export(target, name, type_only, visiting) {
                    ExportLookup::Found(found) => {
                        let kinds = if star.type_only {
                            found.kinds.type_only()
                        } else {
                            found.kinds
                        };
                        if kinds == ExportKinds::default() {
                            continue;
                        }
                        merge_export_match(
                            &mut candidates,
                            ExportMatch {
                                kinds,
                                identity: found.identity,
                            },
                        );
                    }
                    ExportLookup::Ambiguous(origins) => {
                        for origin in origins {
                            if !ambiguous.contains(&origin) {
                                ambiguous.push(origin);
                            }
                        }
                    }
                    ExportLookup::Missing => {}
                }
            }
            if !ambiguous.is_empty() {
                ExportLookup::Ambiguous(ambiguous)
            } else {
                let has_requested_kind = |candidate: &ExportMatch| {
                    if type_only {
                        candidate.kinds.has_type()
                    } else {
                        candidate.kinds.has_value()
                    }
                };
                let relevant = candidates
                    .iter()
                    .filter(|candidate| has_requested_kind(candidate))
                    .collect::<Vec<_>>();
                match relevant.as_slice() {
                    [candidate] => ExportLookup::Found((*candidate).clone()),
                    [] => candidates
                        .first()
                        .cloned()
                        .map(ExportLookup::Found)
                        .unwrap_or(ExportLookup::Missing),
                    _ => ExportLookup::Ambiguous(
                        relevant
                            .into_iter()
                            .map(|candidate| candidate.identity.clone())
                            .collect(),
                    ),
                }
            }
        };
        visiting.remove(&(module_index, name.to_owned(), type_only));
        self.export_cache.insert(key, result.clone());
        result
    }
}

#[derive(Debug, Clone, Default)]
struct NamespaceCandidate {
    values: Vec<ExportIdentity>,
    types: Vec<ExportIdentity>,
}

impl NamespaceCandidate {
    fn add(&mut self, kinds: ExportKinds, identity: &ExportIdentity) {
        if kinds.has_value() && !self.values.contains(identity) {
            self.values.push(identity.clone());
        }
        if kinds.has_type() && !self.types.contains(identity) {
            self.types.push(identity.clone());
        }
    }

    fn merge(&mut self, other: Self) {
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

    fn retain_types(&mut self) {
        self.values.clear();
    }

    fn is_empty(&self) -> bool {
        self.values.is_empty() && self.types.is_empty()
    }
}

fn namespace_export_from_candidate(name: String, candidate: NamespaceCandidate) -> ModuleExport {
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

fn compute_namespace_exports(
    modules: &[ProjectModule],
    by_path: &HashMap<PathBuf, usize>,
) -> Vec<Vec<ModuleExport>> {
    let mut cache = HashMap::new();
    let mut visiting = HashSet::new();
    let mut exports = Vec::with_capacity(modules.len());
    for module_index in 0..modules.len() {
        let namespace =
            namespace_exports_for_module(module_index, modules, by_path, &mut cache, &mut visiting);
        exports.push(
            namespace
                .into_iter()
                .filter(|(_, candidate)| !candidate.is_empty())
                .map(|(name, candidate)| namespace_export_from_candidate(name, candidate))
                .collect(),
        );
    }
    exports
}

fn namespace_exports_for_module(
    module_index: usize,
    modules: &[ProjectModule],
    by_path: &HashMap<PathBuf, usize>,
    cache: &mut HashMap<usize, BTreeMap<String, NamespaceCandidate>>,
    visiting: &mut HashSet<usize>,
) -> BTreeMap<String, NamespaceCandidate> {
    if let Some(cached) = cache.get(&module_index) {
        return cached.clone();
    }
    if !visiting.insert(module_index) {
        return BTreeMap::new();
    }

    let module = &modules[module_index];
    let mut result = BTreeMap::<String, NamespaceCandidate>::new();
    let mut explicit_names = HashSet::<String>::new();

    for (name, entries) in &module.index.direct {
        explicit_names.insert(name.clone());
        let candidate = result.entry(name.clone()).or_default();
        for entry in entries {
            candidate.add(entry.kinds, &entry.identity);
        }
    }

    for reexport in &module.index.reexports {
        explicit_names.insert(reexport.exported.clone());
        let Some(target_index) = resolve_module_index(module, &reexport.source, modules, by_path)
        else {
            continue;
        };
        let target_exports =
            namespace_exports_for_module(target_index, modules, by_path, cache, visiting);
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

    for star in &module.index.star_exports {
        let Some(target_index) = resolve_module_index(module, &star.source, modules, by_path)
        else {
            continue;
        };
        let target_exports =
            namespace_exports_for_module(target_index, modules, by_path, cache, visiting);
        for (name, mut candidate) in target_exports {
            if name == "default" || explicit_names.contains(&name) {
                continue;
            }
            if star.type_only {
                candidate.retain_types();
            }
            if candidate.is_empty() {
                continue;
            }
            result.entry(name).or_default().merge(candidate);
        }
    }

    visiting.remove(&module_index);
    cache.insert(module_index, result.clone());
    result
}

fn resolve_module_index(
    from: &ProjectModule,
    specifier: &str,
    modules: &[ProjectModule],
    by_path: &HashMap<PathBuf, usize>,
) -> Option<usize> {
    if !is_relative_specifier(specifier) {
        return None;
    }
    let candidates = module_candidates(&from.path, specifier);
    let mut matches = candidates
        .iter()
        .filter_map(|candidate| by_path.get(candidate).copied())
        .collect::<Vec<_>>();
    matches.sort_unstable();
    matches.dedup();
    let [module_index] = matches.as_slice() else {
        return None;
    };
    modules.get(*module_index).map(|_| *module_index)
}

fn merge_export_match(candidates: &mut Vec<ExportMatch>, found: ExportMatch) {
    if let Some(existing) = candidates
        .iter_mut()
        .find(|candidate| candidate.identity == found.identity)
    {
        existing.kinds = existing.kinds.merge(found.kinds);
    } else {
        candidates.push(found);
    }
}

fn namespace_path(
    expression: &Expression,
    bindings: &HashMap<String, NamespaceImportBinding>,
) -> Option<(String, Vec<String>)> {
    match &expression.kind {
        ExpressionKind::Identifier(identifier) => bindings
            .contains_key(&identifier.name)
            .then(|| (identifier.name.clone(), Vec::new())),
        ExpressionKind::Parenthesized(inner) => namespace_path(inner, bindings),
        ExpressionKind::Member {
            object, property, ..
        } => {
            let (root, mut path) = namespace_path(object, bindings)?;
            path.push(property.name.clone());
            Some((root, path))
        }
        ExpressionKind::Index { object, index, .. } => {
            let ExpressionKind::StringLiteral(property) = &index.kind else {
                return None;
            };
            let (root, mut path) = namespace_path(object, bindings)?;
            path.push(property.value.clone());
            Some((root, path))
        }
        _ => None,
    }
}

fn build_module_index(file: &SourceFile, module_path: &Path) -> ModuleIndex {
    let mut index = ModuleIndex::default();
    for statement in &file.statements {
        match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => {
                    index_local_declaration(&mut index.local_kinds, declaration);
                }
                ExportKind::DefaultExpression(_)
                | ExportKind::Named { .. }
                | ExportKind::All { .. } => {}
            },
            _ => index_local_declaration(&mut index.local_kinds, statement),
        }
    }
    for statement in &file.statements {
        match &statement.kind {
            StatementKind::Import(import) => index.imports.push(import.clone()),
            StatementKind::Export(export) => index_export(&mut index, export, module_path),
            _ => index_local_declaration(&mut index.local_kinds, statement),
        }
    }
    index
}

fn insert_direct(index: &mut ModuleIndex, name: String, entry: ExportEntry) {
    index.direct.entry(name).or_default().push(entry);
}

fn index_export(index: &mut ModuleIndex, export: &ExportDeclaration, module_path: &Path) {
    match &export.kind {
        ExportKind::Declaration(declaration) => {
            index_local_declaration(&mut index.local_kinds, declaration);
            for (name, kinds, span) in declaration_export_names(declaration) {
                insert_direct(
                    index,
                    name,
                    ExportEntry {
                        kinds,
                        identity: ExportIdentity {
                            module: module_path.to_path_buf(),
                            span,
                        },
                    },
                );
            }
        }
        ExportKind::DefaultDeclaration(declaration) => {
            index_local_declaration(&mut index.local_kinds, declaration);
            let kinds = declaration_export_names(declaration)
                .into_iter()
                .next()
                .map_or(ExportKinds::BOTH, |(_, kinds, _)| kinds);
            insert_direct(
                index,
                "default".to_owned(),
                ExportEntry {
                    kinds,
                    identity: ExportIdentity {
                        module: module_path.to_path_buf(),
                        span: declaration.span,
                    },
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
                    let kinds = index
                        .local_kinds
                        .get(&imported)
                        .copied()
                        .unwrap_or(ExportKinds::BOTH);
                    insert_direct(
                        index,
                        exported,
                        ExportEntry {
                            kinds: if type_only { kinds.type_only() } else { kinds },
                            identity: ExportIdentity {
                                module: module_path.to_path_buf(),
                                span: specifier.span,
                            },
                        },
                    );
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
                let kinds = if *is_type_only {
                    ExportKinds::TYPE
                } else {
                    ExportKinds::BOTH
                };
                insert_direct(
                    index,
                    name,
                    ExportEntry {
                        kinds,
                        identity: ExportIdentity {
                            module: module_path.to_path_buf(),
                            span: namespace.span(),
                        },
                    },
                );
                index.namespace_reexports.push(NamespaceReexport {
                    source: source.value.clone(),
                    exported: module_export_name(namespace),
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

fn index_local_declaration(kinds: &mut HashMap<String, ExportKinds>, statement: &Statement) {
    for (name, export_kinds, _) in declaration_export_names(statement) {
        if name == "default" {
            continue;
        }
        kinds
            .entry(name)
            .and_modify(|existing| *existing = existing.merge(export_kinds))
            .or_insert(export_kinds);
    }
}

fn declaration_export_names(statement: &Statement) -> Vec<(String, ExportKinds, Span)> {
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
            ExportKinds::BOTH,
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
            ExportKinds::VALUE,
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

fn binding_names(pattern: &BindingPattern) -> Vec<(String, Span)> {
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

fn module_export_name(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::Identifier(identifier) => identifier.name.clone(),
        ModuleExportName::String(string) => string.value.clone(),
    }
}

fn import_is_type_only(import: &ImportDeclaration) -> bool {
    import.is_type_only
        || (import.default_import.is_none()
            && import.namespace_import.is_none()
            && !import.named_imports.is_empty()
            && import
                .named_imports
                .iter()
                .all(|specifier| specifier.is_type_only))
}

fn is_relative_specifier(specifier: &str) -> bool {
    specifier.starts_with("./") || specifier.starts_with("../")
}

fn module_candidates(from: &Path, specifier: &str) -> Vec<PathBuf> {
    let base = normalize_path(
        &from
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .join(specifier),
    );
    let mut candidates = vec![base.clone()];
    if base.extension().is_none() {
        candidates.push(base.with_extension("tsp"));
        candidates.push(base.join("index.tsp"));
    }
    candidates.sort();
    candidates.dedup();
    candidates
}

fn normalize_path(path: &Path) -> PathBuf {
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
enum GlobalMemberShape {
    Field,
    Method,
    Getter,
    Setter,
}

#[derive(Debug, Clone)]
struct GlobalMemberRecord {
    shape: GlobalMemberShape,
    signature: Option<String>,
    span: Span,
}

fn collect_global_extensions(
    modules: &[ProjectModuleNode],
    diagnostics: &mut Vec<ProjectDiagnostic>,
) -> (Vec<GlobalInterfaceExtension>, Vec<GlobalExtensionConflict>) {
    let by_path = modules
        .iter()
        .enumerate()
        .map(|(index, module)| (module.path.clone(), index))
        .collect::<HashMap<_, _>>();
    let dynamic_targets = modules
        .iter()
        .flat_map(ProjectModuleNode::dynamic_dependency_paths)
        .map(Path::to_path_buf)
        .collect::<HashSet<_>>();
    let mut incoming = modules
        .iter()
        .flat_map(ProjectModuleNode::static_dependency_paths)
        .map(Path::to_path_buf)
        .collect::<HashSet<_>>();
    incoming.extend(dynamic_targets.iter().cloned());

    let mut visited = HashSet::new();
    let mut stack = modules
        .iter()
        .enumerate()
        .filter_map(|(index, module)| (!incoming.contains(&module.path)).then_some(index))
        .collect::<Vec<_>>();
    while let Some(module_index) = stack.pop() {
        if !visited.insert(module_index) {
            continue;
        }
        for dependency in modules[module_index].static_dependency_paths() {
            if let Some(target) = by_path.get(dependency) {
                stack.push(*target);
            }
        }
    }

    let mut static_adjacency = vec![Vec::new(); modules.len()];
    for (module_index, module) in modules.iter().enumerate() {
        for dependency in module.static_dependency_paths() {
            let Some(target) = by_path.get(dependency).copied() else {
                continue;
            };
            static_adjacency[module_index].push(target);
            static_adjacency[target].push(module_index);
        }
    }
    let mut component_seen = HashSet::new();
    for module_index in 0..modules.len() {
        if visited.contains(&module_index) || !component_seen.insert(module_index) {
            continue;
        }
        let mut component = Vec::new();
        let mut pending = vec![module_index];
        while let Some(current) = pending.pop() {
            component.push(current);
            for next in &static_adjacency[current] {
                if component_seen.insert(*next) {
                    pending.push(*next);
                }
            }
        }
        if component
            .iter()
            .any(|index| dynamic_targets.contains(&modules[*index].path))
        {
            continue;
        }
        visited.extend(component);
    }

    let mut extensions = Vec::new();
    let mut conflicts = Vec::new();
    for (module_index, module) in modules.iter().enumerate() {
        if !visited.contains(&module_index) {
            continue;
        }
        let mut module_extensions = Vec::new();
        for statement in &module.ast.statements {
            let StatementKind::DeclareGlobal(declare_global) = &statement.kind else {
                continue;
            };
            for statement in &declare_global.body {
                let StatementKind::Interface(interface) = &statement.kind else {
                    continue;
                };
                module_extensions.push(GlobalInterfaceExtension {
                    module: module.path.clone(),
                    span: interface.span,
                    interface: interface.clone(),
                });
            }
        }
        detect_global_extension_conflicts(
            &module.path,
            &module_extensions,
            &mut conflicts,
            diagnostics,
        );
        extensions.extend(module_extensions);
    }
    (extensions, conflicts)
}

fn detect_global_extension_conflicts(
    module: &Path,
    extensions: &[GlobalInterfaceExtension],
    conflicts: &mut Vec<GlobalExtensionConflict>,
    diagnostics: &mut Vec<ProjectDiagnostic>,
) {
    let mut members = HashMap::<(String, String), Vec<GlobalMemberRecord>>::new();
    for extension in extensions {
        for member in &extension.interface.members {
            let Some((name, record)) = global_member_record(member) else {
                continue;
            };
            let records = members
                .entry((extension.interface.name.name.clone(), name.clone()))
                .or_default();
            if let Some(previous) = records
                .iter()
                .find(|previous| global_members_conflict(previous, &record))
            {
                let message = format!(
                    "global interface extension `{}.{name}` conflicts with an earlier extension in `{}`",
                    extension.interface.name.name,
                    module.display()
                );
                conflicts.push(GlobalExtensionConflict {
                    module: module.to_path_buf(),
                    interface: extension.interface.name.name.clone(),
                    member: name.clone(),
                    first: previous.span,
                    second: record.span,
                    message: message.clone(),
                });
                diagnostics.push(ProjectDiagnostic {
                    path: module.to_path_buf(),
                    diagnostic: Diagnostic::error_with_code(
                        record.span,
                        "global-extension-conflict",
                        message,
                    ),
                });
            }
            records.push(record);
        }
    }
}

fn global_members_conflict(left: &GlobalMemberRecord, right: &GlobalMemberRecord) -> bool {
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

fn global_member_record(member: &InterfaceMember) -> Option<(String, GlobalMemberRecord)> {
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
        | InterfaceMemberKind::ConstructSignature(_)
        | InterfaceMemberKind::Return(_)
        | InterfaceMemberKind::TypeAlias(_) => None,
    }
}

fn global_method_signature(method: &InterfaceMethodDeclaration) -> String {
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

fn member_name_key(name: &MemberName) -> Option<String> {
    match name {
        MemberName::Identifier(identifier) => Some(identifier.name.clone()),
        MemberName::String(string) => Some(string.value.clone()),
        MemberName::Number { text, .. } => Some(text.clone()),
        MemberName::Computed(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diagnose(files: &[(&str, &str)]) -> Vec<(String, String)> {
        let sources = files
            .iter()
            .map(|(path, source)| ProjectSource::new(*path, *source))
            .collect::<Vec<_>>();
        check_modules(&sources)
            .into_iter()
            .map(|diagnostic| {
                (
                    diagnostic.path.display().to_string(),
                    diagnostic
                        .diagnostic
                        .code
                        .unwrap_or_else(|| "<none>".to_owned()),
                )
            })
            .collect()
    }

    #[test]
    fn resolves_named_default_star_and_reexports() {
        let diagnostics = diagnose(&[
            (
                "src/main.tsp",
                r#"
import defaultExport, { value, type Shape } from "./lib"
import * as Namespace from "./lib"
import { renamed } from "./bridge"
"#,
            ),
            (
                "src/lib.tsp",
                r#"
export default class Main {}
export const value = 1
export interface Shape {}
export { value as renamed }
"#,
            ),
            ("src/bridge.tsp", r#"export { renamed } from "./lib""#),
        ]);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }

    #[test]
    fn reports_missing_and_ambiguous_exports_and_unresolved_modules() {
        let diagnostics = diagnose(&[
            (
                "src/main.tsp",
                r#"
import { missing } from "./a"
import { conflict } from "./a"
import { nowhere } from "./missing"
"#,
            ),
            (
                "src/a.tsp",
                r#"
export * from "./left"
export * from "./right"
"#,
            ),
            ("src/left.tsp", "export const conflict = 1"),
            ("src/right.tsp", "export const conflict = 2"),
        ]);
        assert!(diagnostics
            .iter()
            .any(|(_, code)| code == "module-export-missing"));
        assert!(diagnostics
            .iter()
            .any(|(_, code)| code == "ambiguous-export"));
        assert!(diagnostics
            .iter()
            .any(|(_, code)| code == "module-not-found"));
    }

    #[test]
    fn checks_import_kind_against_export_kind() {
        let diagnostics = diagnose(&[
            (
                "src/main.tsp",
                r#"
import { Contract } from "./types"
import type { runtimeValue } from "./values"
"#,
            ),
            ("src/types.tsp", "export interface Contract {}"),
            ("src/values.tsp", "export const runtimeValue = 1"),
        ]);
        assert_eq!(
            diagnostics
                .iter()
                .filter(|(_, code)| code == "module-export-kind")
                .count(),
            2,
            "{diagnostics:?}"
        );
    }

    #[test]
    fn does_not_treat_default_as_visible_through_star_exports() {
        let diagnostics = diagnose(&[
            ("src/main.tsp", "import { default as value } from \"./a\""),
            ("src/a.tsp", "export * from \"./b\""),
            ("src/b.tsp", "export default 1"),
        ]);
        assert_eq!(
            diagnostics
                .iter()
                .filter(|(_, code)| code == "module-export-missing")
                .count(),
            1,
            "{diagnostics:?}"
        );
    }
}
