use crate::annotations::ConstantStrings;
use crate::ast::*;
use crate::control_flow::CompletionSet as InitializationFlow;
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use crate::static_module_path::ModuleExpressionStrings;
use crate::target::{CompilationTarget, FilteredSource};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

mod extension_initialization;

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
    MacroOnly,
    TypeOnly,
    TypeQuery,
    Dynamic,
}

impl ModuleDependencyKind {
    pub fn is_static(self) -> bool {
        matches!(
            self,
            Self::Static | Self::MacroOnly | Self::TypeOnly | Self::TypeQuery
        )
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

#[derive(Debug, Clone, Default)]
pub(crate) struct LinkedNamespace {
    pub members: BTreeMap<String, LinkedExport>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LinkedExport {
    pub value: Option<LinkedValue>,
    pub ty: Option<LinkedType>,
    pub namespace: Option<LinkedNamespace>,
    pub origin: Option<String>,
}

impl LinkedExport {
    pub(crate) fn has_type(&self) -> bool {
        self.ty.is_some()
    }

    fn type_reference(&self, suffix: &[String]) -> Option<LinkedType> {
        let mut export = self;
        for segment in suffix {
            export = export.namespace.as_ref()?.members.get(segment)?;
        }
        export.ty.clone()
    }

    fn retain_types(&mut self) {
        self.value = None;
        if let Some(LinkedType::Namespace(namespace)) = &mut self.ty {
            namespace.retain_types();
        }
        if let Some(namespace) = &mut self.namespace {
            namespace.retain_types();
        }
    }

    fn merge(&mut self, incoming: LinkedExport) {
        if self.value.is_none() && incoming.value.is_some() {
            self.origin.clone_from(&incoming.origin);
        }
        match (&mut self.value, incoming.value) {
            (None, value) => self.value = value,
            (Some(LinkedValue::Namespace), Some(value)) => self.value = Some(value),
            (Some(_), Some(LinkedValue::Namespace) | None) => {}
            (Some(_), Some(_)) => {}
        }
        match (&mut self.ty, incoming.ty) {
            (None, ty) => self.ty = ty,
            (Some(LinkedType::Namespace(_)), Some(ty)) => self.ty = Some(ty),
            (Some(_), Some(LinkedType::Namespace(_)) | None) => {}
            (Some(_), Some(_)) => {}
        }
        if let Some(incoming_namespace) = incoming.namespace {
            match &mut self.namespace {
                Some(namespace) => namespace.merge(incoming_namespace),
                None => self.namespace = Some(incoming_namespace),
            }
        }
        if self.origin.is_none() {
            self.origin = incoming.origin;
        }
    }
}

impl LinkedNamespace {
    fn merge(&mut self, incoming: LinkedNamespace) {
        for (name, export) in incoming.members {
            self.members
                .entry(name)
                .and_modify(|existing| existing.merge(export.clone()))
                .or_insert(export);
        }
    }

    fn retain_types(&mut self) {
        self.members.retain(|_, export| export.has_type());
        for export in self.members.values_mut() {
            export.retain_types();
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum LinkedValue {
    Variable {
        kind: VariableKind,
        type_node: Option<TypeNode>,
        initializer: Option<Expression>,
    },
    Function(FunctionDeclaration),
    Class {
        declaration: ClassDeclaration,
        canonical: String,
    },
    Enum {
        declaration: EnumDeclaration,
        canonical: String,
    },
    Annotation(crate::annotations::LinkedAnnotation),
    Macro(MacroDeclaration),
    Namespace,
    Expression(Expression),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkedSemanticLiteral {
    Number(String),
    String(String),
    Boolean(bool),
    BigInt(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkedSemanticType {
    This(Option<Box<LinkedSemanticType>>),
    /// Index in the enclosing function signatures' type parameter list, outermost first.
    BoundParameter(usize),
    Unknown,
    Never,
    Void,
    Object,
    Namespace(String),
    Function {
        signatures: Vec<LinkedSemanticFunctionSignature>,
    },
    Tuple(Vec<LinkedSemanticType>),
    ReadonlyTuple(Vec<LinkedSemanticType>),
    Array(Box<LinkedSemanticType>),
    ReadonlyArray(Box<LinkedSemanticType>),
    Promise {
        value: Box<LinkedSemanticType>,
        error: Box<LinkedSemanticType>,
    },
    Class(String),
    GenericClass {
        name: String,
        arguments: Vec<LinkedSemanticType>,
    },
    Interface(String),
    GenericInterface {
        name: String,
        arguments: Vec<LinkedSemanticType>,
    },
    Intersection(Vec<LinkedSemanticType>),
    Union(Vec<LinkedSemanticType>),
    Boolean,
    Number,
    String,
    BigInt,
    Symbol,
    Null,
    Undefined,
    Literal(LinkedSemanticLiteral),
    Enum(String),
    GenericEnum {
        name: String,
        arguments: Vec<LinkedSemanticType>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkedSemanticFunctionSignature {
    pub type_parameters: Vec<LinkedSemanticTypeParameter>,
    pub parameters: Vec<LinkedSemanticFunctionParameter>,
    pub return_type: LinkedSemanticType,
    pub is_construct: bool,
    pub constructor_owner: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkedSemanticTypeParameter {
    pub name: String,
    pub descriptor: Option<crate::resolve::DescriptorParameter>,
    pub constraint: Option<LinkedSemanticType>,
    pub default: Option<LinkedSemanticType>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkedSemanticFunctionParameter {
    pub type_id: LinkedSemanticType,
    pub optional: bool,
    pub is_rest: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LinkedExportSemantic {
    pub value_type: Option<LinkedSemanticType>,
    pub callable_returns: Vec<(Span, LinkedSemanticType)>,
    pub default_parameter_types: HashMap<Span, Vec<Option<TypeNode>>>,
}

#[derive(Debug, Clone, Default)]
struct LinkedSemanticTable {
    exports: HashMap<String, LinkedExportSemantic>,
}

#[derive(Debug, Clone)]
pub(crate) enum LinkedType {
    Annotation {
        declaration: AnnotationDeclaration,
        canonical: String,
    },
    Class {
        declaration: ClassDeclaration,
        canonical: String,
    },
    Interface {
        declaration: InterfaceDeclaration,
        canonical: String,
    },
    Enum {
        declaration: EnumDeclaration,
        canonical: String,
    },
    TypeAlias {
        declaration: TypeAliasDeclaration,
        canonical: String,
    },
    Namespace(LinkedNamespace),
}

impl LinkedType {
    pub(crate) fn canonical(&self) -> Option<&str> {
        match self {
            Self::Annotation { canonical, .. }
            | Self::Class { canonical, .. }
            | Self::Interface { canonical, .. }
            | Self::Enum { canonical, .. }
            | Self::TypeAlias { canonical, .. } => Some(canonical),
            Self::Namespace(_) => None,
        }
    }

    pub(crate) fn arity(&self) -> Option<(usize, usize)> {
        let parameters = match self {
            Self::Annotation { .. } => return Some((0, 0)),
            Self::Class { declaration, .. } => &declaration.type_parameters,
            Self::Interface { declaration, .. } => &declaration.type_parameters,
            Self::Enum { declaration, .. } => &declaration.type_parameters,
            Self::TypeAlias { declaration, .. } => &declaration.type_parameters,
            Self::Namespace(_) => return None,
        };
        Some((
            parameters
                .iter()
                .filter(|parameter| parameter.default.is_none())
                .count(),
            parameters.len(),
        ))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LinkedModule {
    pub path: PathBuf,
    pub exports: BTreeMap<String, LinkedExport>,
    pub initialization_errors: Vec<TypeNode>,
    pub(crate) locals: BTreeMap<String, LinkedExport>,
    namespace_scopes: LinkedNamespaceScopes,
    imports: HashMap<String, LinkedImportBinding>,
    pub(crate) quote_modules: BTreeSet<QuoteModule>,
}

impl LinkedModule {
    pub(crate) fn standard_annotation_binding(&self, name: &str) -> Option<LinkedQuoteBinding> {
        if self.path == Path::new(CORE_STD_DECLARATION_PATH)
            && matches!(
                self.exports
                    .get(name)
                    .and_then(|export| export.value.as_ref()),
                Some(LinkedValue::Macro(_))
            )
        {
            return Some(LinkedQuoteBinding::Standard {
                specifier: "std".to_owned(),
                member: Some(name.to_owned()),
                type_only: false,
            });
        }
        let import = self.imports.get(name)?;
        crate::stdlib::is_std_specifier(&import.source).then(|| LinkedQuoteBinding::Standard {
            specifier: import.source.clone(),
            member: (!import.namespace).then(|| import.imported.clone()),
            type_only: import.type_only,
        })
    }

    pub(crate) fn type_reference(&self, segments: &[String]) -> Option<LinkedType> {
        let (first, rest) = segments.split_first()?;
        self.exports.get(first)?.type_reference(rest)
    }

    pub(crate) fn local_type_reference(&self, segments: &[String]) -> Option<LinkedType> {
        let (first, rest) = segments.split_first()?;
        self.locals.get(first)?.type_reference(rest)
    }

    pub(crate) fn imported_type_reference(
        &self,
        segments: &[String],
        project: Option<&LinkedProject>,
    ) -> Option<LinkedType> {
        let (first, rest) = segments.split_first()?;
        let binding = self.imports.get(first)?;
        let target = if crate::stdlib::is_std_specifier(&binding.source) {
            let member = if binding.namespace {
                rest.first()?
            } else {
                &binding.imported
            };
            crate::stdlib::export(&binding.source, member)?;
            standard_declaration_module(&binding.source)?
        } else {
            project?.resolve_module(&self.path, &binding.source)?
        };
        if binding.namespace {
            target.type_reference(rest)
        } else {
            target.exports.get(&binding.imported)?.type_reference(rest)
        }
    }

    pub(crate) fn namespace_type_reference(
        &self,
        span: Span,
        segments: &[String],
    ) -> Option<&LinkedType> {
        let (first, rest) = segments.split_first()?;
        let mut active = self
            .namespace_scopes
            .blocks
            .iter()
            .filter(|block| block.span.start <= span.start && span.end <= block.span.end)
            .collect::<Vec<_>>();
        if active.is_empty() {
            return None;
        }
        active.sort_unstable_by_key(|block| block.span.end - block.span.start);
        let mut export = active
            .iter()
            .find_map(|block| {
                block
                    .locals
                    .get(first)
                    .filter(|export| export.has_type())
                    .or_else(|| {
                        self.namespace_scopes
                            .members
                            .get(&block.origin)?
                            .members
                            .get(first)
                            .filter(|export| export.has_type())
                    })
            })
            .or_else(|| self.locals.get(first).filter(|export| export.has_type()))?;
        for segment in rest {
            let origin = export.origin.as_deref();
            export = active
                .iter()
                .find(|block| Some(block.origin.as_str()) == origin)
                .and_then(|block| block.locals.get(segment))
                .filter(|export| export.has_type())
                .or_else(|| {
                    self.namespace_scopes
                        .members
                        .get(origin?)?
                        .members
                        .get(segment)
                })
                .or_else(|| export.namespace.as_ref()?.members.get(segment))?;
        }
        export.ty.as_ref()
    }

    pub(crate) fn local_types(&self) -> impl Iterator<Item = &LinkedType> {
        self.namespace_scopes
            .blocks
            .iter()
            .flat_map(|block| block.locals.values())
            .chain(self.locals.values())
            .filter_map(|export| export.ty.as_ref())
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LinkedProject {
    modules: BTreeMap<PathBuf, Rc<LinkedModule>>,
    semantics: Rc<RefCell<LinkedSemanticTable>>,
    module_expression_strings: Rc<HashMap<PathBuf, ModuleExpressionStrings>>,
}

impl LinkedProject {
    pub(crate) fn with_module_expression_strings(
        mut self,
        paths: HashMap<PathBuf, ModuleExpressionStrings>,
    ) -> Self {
        self.module_expression_strings = Rc::new(paths);
        self
    }

    pub(crate) fn modules(&self) -> impl Iterator<Item = &Rc<LinkedModule>> {
        self.modules.values()
    }

    pub(crate) fn module(&self, path: impl AsRef<Path>) -> Option<Rc<LinkedModule>> {
        self.modules.get(&normalize_path(path.as_ref())).cloned()
    }

    pub(crate) fn quote_module(&self, path: &Path) -> Option<Rc<LinkedModule>> {
        self.module(path).or_else(|| {
            let directory = std::env::current_dir().ok()?;
            self.module(path.strip_prefix(directory).ok()?)
        })
    }

    pub(crate) fn quote_scope_binding(
        &self,
        path: &Path,
        name: &str,
    ) -> Option<LinkedQuoteBinding> {
        let module = self.quote_module(path)?;
        if let Some(export) = module.locals.get(name).cloned() {
            return Some(LinkedQuoteBinding::Named {
                import: Box::new(LinkedImport {
                    module,
                    export,
                    type_only: false,
                }),
                local: true,
            });
        }
        let import = module.imports.get(name)?;
        if let Some(binding) = module.standard_annotation_binding(name) {
            return Some(binding);
        }
        let target = self.resolve_module(&module.path, &import.source)?;
        if import.namespace {
            return Some(LinkedQuoteBinding::Namespace(LinkedNamespaceImport {
                module: target,
                type_only: import.type_only,
            }));
        }
        let export = target.exports.get(&import.imported)?.clone();
        let definition = export
            .origin
            .as_deref()
            .and_then(|origin| origin.rsplit_once("::"))
            .and_then(|(path, _)| self.module(path))
            .unwrap_or(target);
        Some(LinkedQuoteBinding::Named {
            import: Box::new(LinkedImport {
                module: definition,
                export,
                type_only: import.type_only,
            }),
            local: false,
        })
    }

    pub(crate) fn resolve_module(&self, from: &Path, specifier: &str) -> Option<Rc<LinkedModule>> {
        let candidates = module_candidates(from, specifier);
        let mut matches = candidates
            .iter()
            .filter_map(|candidate| self.modules.get(candidate).cloned())
            .collect::<Vec<_>>();
        matches.sort_by(|left, right| left.path.cmp(&right.path));
        matches.dedup_by(|left, right| left.path == right.path);
        let [module] = matches.as_slice() else {
            return None;
        };
        Some(module.clone())
    }

    pub(crate) fn export_semantic(&self, origin: &str) -> Option<LinkedExportSemantic> {
        self.semantics.borrow().exports.get(origin).cloned()
    }

    pub(crate) fn record_export_value_type(&self, origin: String, ty: LinkedSemanticType) {
        self.semantics
            .borrow_mut()
            .exports
            .entry(origin)
            .or_default()
            .value_type = Some(ty);
    }

    pub(crate) fn record_default_parameter_types(
        &self,
        origin: String,
        span: Span,
        types: Vec<Option<TypeNode>>,
    ) {
        self.semantics
            .borrow_mut()
            .exports
            .entry(origin)
            .or_default()
            .default_parameter_types
            .insert(span, types);
    }

    pub(crate) fn record_export_callable_return(
        &self,
        origin: String,
        span: Span,
        inferred: LinkedSemanticType,
    ) {
        let mut semantics = self.semantics.borrow_mut();
        let export = semantics.exports.entry(origin).or_default();
        if let Some((_, existing)) = export
            .callable_returns
            .iter_mut()
            .find(|(candidate, _)| *candidate == span)
        {
            *existing = inferred;
        } else {
            export.callable_returns.push((span, inferred));
        }
    }

    pub(crate) fn import_environment(
        &self,
        current: &Path,
        file: &SourceFile,
    ) -> LinkedImportEnvironment {
        let mut environment = self.import_bindings(current, file);
        environment.project = self.clone();
        environment
    }

    fn import_bindings(&self, current: &Path, file: &SourceFile) -> LinkedImportEnvironment {
        let mut environment = LinkedImportEnvironment {
            current: normalize_path(current),
            ..LinkedImportEnvironment::default()
        };
        for statement in &file.statements {
            let StatementKind::Import(import) = &statement.kind else {
                continue;
            };
            if crate::stdlib::is_std_specifier(&import.source.value) {
                continue;
            }
            let Some(module) = self.resolve_module(current, &import.source.value) else {
                continue;
            };
            let import_type_only = import.is_type_only;
            if let Some(default) = &import.default_import {
                if let Some(export) = module.exports.get("default").cloned() {
                    environment.named.insert(
                        default.name.clone(),
                        LinkedImport {
                            module: module.clone(),
                            export,
                            type_only: import_type_only,
                        },
                    );
                }
            }
            if let Some(namespace) = &import.namespace_import {
                environment.namespaces.insert(
                    namespace.name.clone(),
                    LinkedNamespaceImport {
                        module: module.clone(),
                        type_only: import_type_only,
                    },
                );
            }
            for specifier in &import.named_imports {
                let imported = module_export_name(&specifier.imported);
                let local = specifier
                    .local
                    .as_ref()
                    .map_or_else(|| imported.clone(), |local| local.name.clone());
                let Some(export) = module.exports.get(&imported).cloned() else {
                    continue;
                };
                environment.named.insert(
                    local,
                    LinkedImport {
                        module: module.clone(),
                        export,
                        type_only: import_type_only || specifier.is_type_only,
                    },
                );
            }
        }
        environment
    }

    pub(crate) fn populate_module_initialization_errors(
        &mut self,
        modules: &[(PathBuf, FilteredSource)],
        static_dependencies: &HashMap<PathBuf, Vec<PathBuf>>,
        global_extensions: &[GlobalInterfaceExtension],
    ) {
        let modules = modules
            .iter()
            .map(|(path, filtered)| (normalize_path(path), filtered))
            .collect::<Vec<_>>();
        let paths = modules
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        let by_path = paths
            .iter()
            .enumerate()
            .map(|(index, path)| (path.clone(), index))
            .collect::<HashMap<_, _>>();
        let dependencies = paths
            .iter()
            .map(|path| {
                static_dependencies
                    .get(path)
                    .into_iter()
                    .flatten()
                    .filter_map(|dependency| by_path.get(&normalize_path(dependency)).copied())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let mut initialization_errors = vec![Vec::new(); paths.len()];

        loop {
            self.replace_module_initialization_errors(&paths, &initialization_errors);
            let mut next = initialization_errors.clone();
            for (index, (_, filtered)) in modules.iter().enumerate() {
                let environment = self.import_environment(&paths[index], &filtered.source_file);
                let own = crate::resolve::module_initialization_error_types(
                    filtered,
                    environment,
                    global_extensions,
                    &paths[index],
                );
                let mut combined = Vec::new();
                add_initialization_errors(&mut combined, own);
                for dependency in &dependencies[index] {
                    add_initialization_errors(
                        &mut combined,
                        initialization_errors[*dependency].clone(),
                    );
                }
                next[index] = combined;
            }
            if initialization_errors_equal(&initialization_errors, &next) {
                break;
            }
            initialization_errors = next;
        }

        self.replace_module_initialization_errors(&paths, &initialization_errors);
    }

    fn replace_module_initialization_errors(
        &mut self,
        paths: &[PathBuf],
        initialization_errors: &[Vec<TypeNode>],
    ) {
        for (index, path) in paths.iter().enumerate() {
            let Some(module) = self.modules.get_mut(path) else {
                continue;
            };
            let mut replacement = (**module).clone();
            replacement.initialization_errors = initialization_errors[index].clone();
            *module = Rc::new(replacement);
        }
    }
}

fn add_initialization_errors(errors: &mut Vec<TypeNode>, incoming: Vec<TypeNode>) {
    for error in incoming {
        if !errors.contains(&error) {
            errors.push(error);
        }
    }
}

fn initialization_errors_equal(left: &[Vec<TypeNode>], right: &[Vec<TypeNode>]) -> bool {
    left.iter().zip(right).all(|(left, right)| {
        left.len() == right.len() && left.iter().all(|error| right.contains(error))
    })
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LinkedImportEnvironment {
    pub named: HashMap<String, LinkedImport>,
    pub namespaces: HashMap<String, LinkedNamespaceImport>,
    pub project: LinkedProject,
    pub current: PathBuf,
}

impl LinkedImportEnvironment {
    pub(crate) fn resolve_module(&self, specifier: &str) -> Option<Rc<LinkedModule>> {
        self.project.resolve_module(&self.current, specifier)
    }

    pub(crate) fn expression_string(&self, expression: &Expression) -> Option<&str> {
        self.project
            .module_expression_strings
            .get(&self.current)?
            .get(expression)
    }

    pub(crate) fn resolve_dynamic_import(
        &self,
        import: &ImportExpression,
    ) -> Option<Rc<LinkedModule>> {
        let specifier = match &import.argument.kind {
            ExpressionKind::StringLiteral(source) => source.value.as_str(),
            _ => self.expression_string(&import.argument)?,
        };
        self.resolve_module(specifier)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LinkedImport {
    pub module: Rc<LinkedModule>,
    pub export: LinkedExport,
    pub type_only: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct LinkedNamespaceImport {
    pub module: Rc<LinkedModule>,
    pub type_only: bool,
}

pub(crate) enum LinkedQuoteBinding {
    Named {
        import: Box<LinkedImport>,
        local: bool,
    },
    Namespace(LinkedNamespaceImport),
    Standard {
        specifier: String,
        member: Option<String>,
        type_only: bool,
    },
}

impl LinkedQuoteBinding {
    pub(crate) fn type_canonical(&self, suffix: &[String]) -> Option<String> {
        match self {
            Self::Named { import, .. } => Some(
                import
                    .export
                    .type_reference(suffix)?
                    .canonical()?
                    .to_owned(),
            ),
            Self::Namespace(import) => Some(
                import
                    .module
                    .type_reference(suffix)?
                    .canonical()?
                    .to_owned(),
            ),
            Self::Standard {
                specifier, member, ..
            } => {
                let name = match (member, suffix) {
                    (Some(member), []) | (None, [member]) => member,
                    _ => return None,
                };
                let export = crate::stdlib::export(specifier, name)?;
                export.has_type().then(|| export.identity.to_owned())
            }
        }
    }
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
    pub first_module: PathBuf,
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

    /// Paths a source host can probe, including candidates for still-unresolved imports.
    pub fn dependency_candidates(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.modules.iter().flat_map(|module| {
            module
                .static_dependencies
                .iter()
                .chain(&module.dynamic_dependencies)
                .filter(|dep| is_relative_specifier(&dep.specifier))
                .flat_map(|dep| module_candidates(&module.path, &dep.specifier))
        })
    }

    pub fn module(&self, path: impl AsRef<Path>) -> Option<&ProjectModuleNode> {
        let path = normalize_path(path.as_ref());
        self.modules.iter().find(|module| module.path == path)
    }

    pub fn diagnostics(&self) -> &[ProjectDiagnostic] {
        &self.diagnostics
    }

    /// Includes files that could not be parsed, with the phase that produced each diagnostic.
    pub fn diagnostics_with_phase(
        &self,
    ) -> impl Iterator<Item = (&Path, crate::CheckPhase, &Diagnostic)> {
        self.diagnostics
            .iter()
            .map(|entry| {
                (
                    entry.path.as_path(),
                    crate::CheckPhase::Project,
                    &entry.diagnostic,
                )
            })
            .chain(self.parse_failures.iter().flat_map(|failure| {
                failure.diagnostics.iter().map(|diagnostic| {
                    (failure.path.as_path(), crate::CheckPhase::Parse, diagnostic)
                })
            }))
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
    is_macro: bool,
}

impl ExportIdentity {
    fn declaration(module: &Path, span: Span, statement: &Statement) -> Self {
        Self {
            module: module.to_path_buf(),
            span,
            is_macro: matches!(&statement.kind, StatementKind::Macro(_)),
        }
    }
}

fn namespace_export_identity(module: &Path) -> ExportIdentity {
    ExportIdentity {
        module: normalize_path(module),
        span: Span::empty(0),
        is_macro: false,
    }
}

fn std_export_identity(specifier: &str, export: &crate::stdlib::StdExport) -> ExportIdentity {
    ExportIdentity {
        module: PathBuf::from(format!("<std:{specifier}:{}>", export.identity)),
        span: Span::empty(0),
        is_macro: export.kind.is_builtin_macro(),
    }
}

fn std_export_kinds(export: &crate::stdlib::StdExport) -> ExportKinds {
    ExportKinds {
        value: export.has_value(),
        ty: export.has_type(),
    }
}

fn std_namespace_export_identity(specifier: &str) -> ExportIdentity {
    ExportIdentity {
        module: PathBuf::from(format!("<std:{specifier}>")),
        span: Span::empty(0),
        is_macro: false,
    }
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
struct PendingLocalReexport {
    imported: String,
    exported: String,
    type_only: bool,
    span: Span,
}

#[derive(Debug, Clone)]
struct ImportBinding {
    source: String,
    imported: String,
    type_only: bool,
    namespace: bool,
}

#[derive(Debug, Clone, Default)]
struct LocalExport {
    value: Option<ExportIdentity>,
    ty: Option<ExportIdentity>,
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

enum ExportLookup<'a> {
    Available,
    WrongKind,
    Ambiguous(&'a [ExportIdentity]),
    Missing,
}

#[derive(Debug, Clone, Default)]
struct ModuleIndex {
    direct: HashMap<String, Vec<ExportEntry>>,
    reexports: Vec<Reexport>,
    local_reexports: Vec<Reexport>,
    pending_local_reexports: Vec<PendingLocalReexport>,
    star_exports: Vec<StarExport>,
    namespace_reexports: Vec<NamespaceReexport>,
    locals: HashMap<String, LocalExport>,
    imports: Vec<ImportDeclaration>,
}

#[derive(Debug)]
struct ProjectModule {
    path: PathBuf,
    index: ModuleIndex,
    file: SourceFile,
}

#[derive(Debug, Clone)]
struct LinkedReexport {
    source: String,
    imported: String,
    exported: String,
    type_only: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct LinkedImportBinding {
    pub(crate) source: String,
    pub(crate) imported: String,
    pub(crate) type_only: bool,
    namespace: bool,
}

#[derive(Debug, Clone)]
struct LinkedStarExport {
    source: String,
    type_only: bool,
}

#[derive(Debug, Clone)]
struct LinkedNamespaceReexport {
    source: String,
    exported: String,
    type_only: bool,
}

type LinkedExports = BTreeMap<String, LinkedExport>;
type LoadExports<'a> = dyn FnMut(&str) -> LinkedExports + 'a;

#[derive(Debug, Clone)]
struct LinkedNamespaceBlock {
    span: Span,
    origin: String,
    locals: LinkedExports,
}

#[derive(Debug, Clone, Default)]
struct LinkedNamespaceScopes {
    blocks: Vec<LinkedNamespaceBlock>,
    members: BTreeMap<String, LinkedNamespace>,
}

fn linked_canonical(module_path: &Path, qualified: &str) -> String {
    format!("{}::{qualified}", normalize_path(module_path).display())
}

pub(crate) fn linked_origin(module_path: &Path, name: &str) -> String {
    linked_canonical(module_path, name)
}

fn linked_namespace_origin(module_path: &Path) -> String {
    linked_canonical(module_path, "<namespace>")
}

fn linked_std_namespace_origin(specifier: &str) -> String {
    format!("<std:{specifier}>::<namespace>")
}

fn linked_std_exports() -> LinkedExports {
    use crate::stdlib::{StdEnumMemberValue, StdExportKind};

    let core = standard_declaration_module("std");
    let mut exports = BTreeMap::new();
    for export in crate::stdlib::module_exports("std").into_iter().flatten() {
        let canonical = export.identity.to_owned();
        let linked = match export.kind {
            StdExportKind::BuiltinMacro => {
                let Some(mut declaration) = core
                    .as_ref()
                    .and_then(|module| module.exports.get(export.name))
                    .cloned()
                else {
                    continue;
                };
                declaration.origin = Some(canonical);
                declaration
            }
            StdExportKind::MetaAnnotation => LinkedExport {
                value: Some(LinkedValue::Variable {
                    kind: VariableKind::Const,
                    type_node: None,
                    initializer: None,
                }),
                origin: Some(canonical),
                ..LinkedExport::default()
            },
            _ if crate::annotations::StdEnum::from_std_export(export.name).is_some() => {
                let Some(members) = export.enum_members else {
                    continue;
                };
                let span = Span::empty(0);
                let declaration = EnumDeclaration {
                    span,
                    annotations: Vec::new(),
                    name: Identifier::new(span, export.name),
                    type_parameters: Vec::new(),
                    members: members
                        .iter()
                        .filter_map(|member| {
                            let kind = match member.value? {
                                StdEnumMemberValue::Number(value) => {
                                    ExpressionKind::NumberLiteral(value.to_string())
                                }
                                StdEnumMemberValue::String(value) => {
                                    ExpressionKind::StringLiteral(StringLiteral {
                                        span,
                                        value: value.to_owned(),
                                    })
                                }
                            };
                            Some(EnumMember {
                                span,
                                name: Identifier::new(span, member.name),
                                member_type: None,
                                fields: None,
                                initializer: Some(Expression { span, kind }),
                            })
                        })
                        .collect(),
                };
                LinkedExport {
                    value: Some(LinkedValue::Enum {
                        declaration: declaration.clone(),
                        canonical: canonical.clone(),
                    }),
                    ty: Some(LinkedType::Enum {
                        declaration,
                        canonical: canonical.clone(),
                    }),
                    namespace: None,
                    origin: Some(canonical),
                }
            }
            _ if crate::stdlib::core_export_uses_declaration(export.name) => {
                let Some(declaration) = core
                    .as_ref()
                    .and_then(|module| module.exports.get(export.name))
                else {
                    continue;
                };
                declaration.clone()
            }
            _ => continue,
        };
        exports.insert(export.name.to_owned(), linked);
    }
    exports
}

fn linked_namespace_reexport_origin(
    from: &Path,
    specifier: &str,
    by_path: &HashMap<PathBuf, usize>,
) -> Option<String> {
    if crate::stdlib::is_std_specifier(specifier) {
        return Some(linked_std_namespace_origin(specifier));
    }
    resolve_module_path(from, specifier, by_path).map(|path| linked_namespace_origin(&path))
}

fn merge_linked_export(
    exports: &mut BTreeMap<String, LinkedExport>,
    name: String,
    export: LinkedExport,
) {
    exports
        .entry(name)
        .and_modify(|existing| existing.merge(export.clone()))
        .or_insert(export);
}

fn linked_enum_category(
    declaration: &EnumDeclaration,
    module: &Path,
    statements: &[Statement],
    load: &mut LoadExports<'_>,
) -> EnumCategory {
    if declaration.annotations.is_empty() {
        return declaration.category(false);
    }
    let bindings = collect_linked_import_bindings(statements);
    let transparent = declaration.annotations.iter().any(|annotation| {
        let Some((root, rest)) = annotation.name.segments.split_first() else {
            return false;
        };
        if module == Path::new(CORE_STD_DECLARATION_PATH)
            && root.name == "Transparent"
            && rest.is_empty()
        {
            return true;
        }
        let Some(binding) = bindings
            .get(&root.name)
            .filter(|binding| !binding.type_only)
        else {
            return false;
        };
        let (name, rest) = if binding.namespace {
            let Some((first, rest)) = rest.split_first() else {
                return false;
            };
            (first.name.as_str(), rest)
        } else {
            (binding.imported.as_str(), rest)
        };
        if crate::stdlib::is_std_specifier(&binding.source) {
            return binding.source == "std" && name == "Transparent" && rest.is_empty();
        }
        let exports = load(&binding.source);
        let item = rest.iter().fold(exports.get(name), |item, segment| {
            item?.namespace.as_ref()?.members.get(&segment.name)
        });
        item.is_some_and(|item| {
            item.value.is_some() && item.origin.as_deref() == Some("std:BuiltinMacro.Transparent")
        })
    });
    declaration.category(transparent)
}

#[allow(clippy::too_many_arguments)]
fn linked_export_for_declaration(
    statement: &Statement,
    module_path: &Path,
    parent: &str,
    name: &str,
    file_statements: &[Statement],
    by_path: &HashMap<PathBuf, usize>,
    load: &mut LoadExports<'_>,
    namespaces: &mut LinkedNamespaceScopes,
) -> Option<LinkedExport> {
    let qualified = if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}.{name}")
    };
    let canonical = linked_canonical(module_path, &qualified);
    match &statement.kind {
        StatementKind::Class(class) => Some(LinkedExport {
            value: Some(LinkedValue::Class {
                declaration: class.clone(),
                canonical: canonical.clone(),
            }),
            ty: Some(LinkedType::Class {
                declaration: class.clone(),
                canonical: canonical.clone(),
            }),
            namespace: None,
            origin: Some(canonical),
        }),
        StatementKind::Function(function) => Some(LinkedExport {
            value: Some(LinkedValue::Function(function.clone())),
            ty: None,
            namespace: None,
            origin: Some(canonical),
        }),
        StatementKind::Enum(enum_declaration) => Some(LinkedExport {
            value: linked_enum_category(enum_declaration, module_path, file_statements, load)
                .has_value()
                .then(|| LinkedValue::Enum {
                    declaration: enum_declaration.clone(),
                    canonical: canonical.clone(),
                }),
            ty: Some(LinkedType::Enum {
                declaration: enum_declaration.clone(),
                canonical: canonical.clone(),
            }),
            namespace: None,
            origin: Some(canonical),
        }),
        StatementKind::Interface(interface) => Some(LinkedExport {
            value: None,
            ty: Some(LinkedType::Interface {
                declaration: interface.clone(),
                canonical: canonical.clone(),
            }),
            namespace: None,
            origin: Some(canonical),
        }),
        StatementKind::TypeAlias(type_alias) => Some(LinkedExport {
            value: None,
            ty: Some(LinkedType::TypeAlias {
                declaration: type_alias.clone(),
                canonical: canonical.clone(),
            }),
            namespace: None,
            origin: Some(canonical),
        }),
        StatementKind::Annotation(annotation) => Some(LinkedExport {
            value: Some(LinkedValue::Annotation({
                let mut rule = crate::annotations::annotation_rule_from_declaration(
                    annotation,
                    file_statements,
                    None,
                );
                rule.identity = canonical.clone();
                crate::annotations::LinkedAnnotation {
                    declaration: annotation.clone(),
                    rule,
                }
            })),
            ty: Some(LinkedType::Annotation {
                declaration: annotation.clone(),
                canonical: canonical.clone(),
            }),
            namespace: None,
            origin: Some(canonical),
        }),
        StatementKind::Macro(macro_declaration) => Some(LinkedExport {
            value: Some(LinkedValue::Macro(macro_declaration.clone())),
            ty: None,
            namespace: None,
            origin: Some(canonical),
        }),
        StatementKind::Namespace(namespace) => {
            let mut path = qualified.clone();
            let mut prefixes = Vec::new();
            for segment in namespace.name.segments.iter().skip(1) {
                prefixes.push((path.clone(), segment.name.clone()));
                path.push('.');
                path.push_str(&segment.name);
            }
            let scope = linked_scope_bindings(
                &namespace.body,
                module_path,
                &path,
                Some(namespace.span),
                file_statements,
                by_path,
                load,
                namespaces,
            );
            let origin = linked_canonical(module_path, &path);
            namespaces.blocks.push(LinkedNamespaceBlock {
                span: namespace.span,
                origin: origin.clone(),
                locals: scope.locals,
            });
            let mut members = scope.exports;
            for (prefix, name) in prefixes.into_iter().rev() {
                let export = linked_namespace_declaration(
                    linked_canonical(module_path, &path),
                    members,
                    namespaces,
                );
                members = BTreeMap::from([(name, export)]);
                path = prefix;
            }
            Some(linked_namespace_declaration(canonical, members, namespaces))
        }
        StatementKind::Variable(variable) => {
            let declaration = variable.declarations.iter().find(|declaration| {
                binding_names(&declaration.pattern)
                    .iter()
                    .any(|(binding, _)| binding == name)
            })?;
            Some(LinkedExport {
                value: Some(LinkedValue::Variable {
                    kind: variable.kind,
                    type_node: declaration.type_node.clone(),
                    initializer: declaration.initializer.clone(),
                }),
                ty: None,
                namespace: None,
                origin: Some(canonical),
            })
        }
        StatementKind::Using(using_statement) => {
            let declaration = using_statement
                .declarations
                .iter()
                .find(|declaration| declaration.name.name == name)?;
            Some(LinkedExport {
                value: Some(LinkedValue::Variable {
                    kind: VariableKind::Const,
                    type_node: declaration.type_node.clone(),
                    initializer: Some(declaration.initializer.clone()),
                }),
                ty: None,
                namespace: None,
                origin: Some(canonical),
            })
        }
        _ => None,
    }
}

fn linked_namespace_declaration(
    origin: String,
    members: LinkedExports,
    namespaces: &mut LinkedNamespaceScopes,
) -> LinkedExport {
    let namespace = LinkedNamespace { members };
    namespaces
        .members
        .entry(origin.clone())
        .or_default()
        .merge(namespace.clone());
    LinkedExport {
        value: Some(LinkedValue::Namespace),
        ty: Some(LinkedType::Namespace(namespace.clone())),
        namespace: Some(namespace),
        origin: Some(origin),
    }
}

#[allow(clippy::too_many_arguments)]
fn add_linked_declaration(
    exports: &mut BTreeMap<String, LinkedExport>,
    statement: &Statement,
    module_path: &Path,
    parent: &str,
    file_statements: &[Statement],
    by_path: &HashMap<PathBuf, usize>,
    load: &mut LoadExports<'_>,
    namespaces: &mut LinkedNamespaceScopes,
) {
    for (name, _, _) in declaration_export_names(statement) {
        if let Some(export) = linked_export_for_declaration(
            statement,
            module_path,
            parent,
            &name,
            file_statements,
            by_path,
            load,
            namespaces,
        ) {
            merge_linked_export(exports, name, export);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_linked_locals(
    statements: &[Statement],
    module_path: &Path,
    parent: &str,
    block_span: Option<Span>,
    file_statements: &[Statement],
    by_path: &HashMap<PathBuf, usize>,
    load: &mut LoadExports<'_>,
    namespaces: &mut LinkedNamespaceScopes,
) -> BTreeMap<String, LinkedExport> {
    let mut locals = BTreeMap::new();
    let private_parent =
        block_span.map(|span| format!("{parent}#block{}:{}", span.start, span.end));
    let private_parent = private_parent.as_deref().unwrap_or(parent);
    for statement in statements {
        let (declaration, parent) = match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration) => (declaration.as_ref(), parent),
                ExportKind::DefaultDeclaration(declaration) => {
                    (declaration.as_ref(), private_parent)
                }
                _ => continue,
            },
            _ => (statement, private_parent),
        };
        add_linked_declaration(
            &mut locals,
            declaration,
            module_path,
            parent,
            file_statements,
            by_path,
            load,
            namespaces,
        );
    }
    locals
}

pub(crate) const CORE_STD_DECLARATION_PATH: &str = "<std:std>";

pub(crate) fn type_definition_module(
    canonical: &str,
    project: Option<&LinkedProject>,
) -> Option<Rc<LinkedModule>> {
    if let Some((path, _)) = canonical.rsplit_once("::") {
        return match path
            .strip_prefix("<std:")
            .and_then(|path| path.strip_suffix('>'))
        {
            Some(specifier) => standard_declaration_module(specifier),
            None => project?.quote_module(Path::new(path)),
        };
    }
    ["std/collections", "std/async", "std"]
        .into_iter()
        .find(|specifier| crate::stdlib::export(specifier, canonical).is_some())
        .and_then(standard_declaration_module)
}

pub(crate) fn core_std_origin(name: &str) -> String {
    format!("{CORE_STD_DECLARATION_PATH}::{name}")
}

pub(crate) fn std_prelude_class_name(canonical: &str) -> Option<&'static str> {
    let (module, name) = canonical.split_once("::")?;
    if module != CORE_STD_DECLARATION_PATH {
        return None;
    }
    crate::stdlib::PRELUDE_VALUES
        .iter()
        .copied()
        .find(|candidate| *candidate == name)
}

fn use_standard_export_identity(export: &mut LinkedExport, identity: &str) {
    if let Some(LinkedValue::Class { canonical, .. }) | Some(LinkedValue::Enum { canonical, .. }) =
        export.value.as_mut()
    {
        *canonical = identity.to_owned();
    }
    match export.ty.as_mut() {
        Some(
            LinkedType::Annotation { canonical, .. }
            | LinkedType::Class { canonical, .. }
            | LinkedType::Interface { canonical, .. }
            | LinkedType::Enum { canonical, .. }
            | LinkedType::TypeAlias { canonical, .. },
        ) => *canonical = identity.to_owned(),
        Some(LinkedType::Namespace(_)) | None => {}
    }
    export.origin = Some(identity.to_owned());
}

fn align_standard_export_contract(export: &mut LinkedExport, specifier: &str, name: &str) {
    let Some(contract) = crate::stdlib::type_contract_for_export(specifier, name) else {
        return;
    };
    fn align(parameters: &mut [TypeParameter], contract: &[&str]) {
        if parameters.len() != contract.len() {
            return;
        }
        for (parameter, contract) in parameters.iter_mut().zip(contract) {
            if !contract.contains(" extends ") && !contract.contains('=') {
                parameter.constraint = None;
                parameter.default = None;
            }
        }
    }
    match export.value.as_mut() {
        Some(LinkedValue::Class { declaration, .. }) => {
            align(&mut declaration.type_parameters, contract.type_parameters);
        }
        Some(LinkedValue::Enum { declaration, .. }) => {
            align(&mut declaration.type_parameters, contract.type_parameters);
        }
        _ => {}
    }
    match export.ty.as_mut() {
        Some(LinkedType::Class { declaration, .. }) => {
            align(&mut declaration.type_parameters, contract.type_parameters);
        }
        Some(LinkedType::Interface { declaration, .. }) => {
            align(&mut declaration.type_parameters, contract.type_parameters);
        }
        Some(LinkedType::Enum { declaration, .. }) => {
            align(&mut declaration.type_parameters, contract.type_parameters);
        }
        Some(LinkedType::TypeAlias { declaration, .. }) => {
            align(&mut declaration.type_parameters, contract.type_parameters);
        }
        Some(LinkedType::Annotation { .. }) | Some(LinkedType::Namespace(_)) | None => {}
    }
}

pub(crate) fn standard_declaration_module(specifier: &str) -> Option<Rc<LinkedModule>> {
    thread_local! {
        static CORE: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static OPERATOR: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static COLLECTIONS: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static ASYNC: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static BINARY: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static UTILS: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static AST: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static PROCESS: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
    }
    let slot = match specifier {
        "std" => &CORE,
        "std/operator" => &OPERATOR,
        "std/collections" => &COLLECTIONS,
        "std/async" => &ASYNC,
        "std/binary" => &BINARY,
        "std/utils" => &UTILS,
        "std/ast" => &AST,
        "std/process" => &PROCESS,
        _ => return None,
    };
    slot.with(|module| {
        module
            .get_or_init(|| {
                let source = crate::stdlib_sources::source(specifier)?;
                let file =
                    crate::parse_syntax_with_kind(source, SourceFileKind::Declaration).ok()?;
                let path = if specifier == "std" {
                    PathBuf::from(CORE_STD_DECLARATION_PATH)
                } else {
                    PathBuf::from(format!("<std:{specifier}>"))
                };
                let mut exports = build_linked_locals(
                    &file.statements,
                    &path,
                    "",
                    None,
                    &file.statements,
                    &HashMap::new(),
                    &mut |_| BTreeMap::new(),
                    &mut LinkedNamespaceScopes::default(),
                );
                if matches!(specifier, "std/collections" | "std/async") {
                    for (name, export) in &mut exports {
                        let Some(identity) =
                            crate::stdlib::export(specifier, name).map(|export| export.identity)
                        else {
                            continue;
                        };
                        use_standard_export_identity(export, identity);
                        align_standard_export_contract(export, specifier, name);
                    }
                }
                Some(Rc::new(LinkedModule {
                    path,
                    exports,
                    initialization_errors: Vec::new(),
                    locals: BTreeMap::new(),
                    namespace_scopes: LinkedNamespaceScopes::default(),
                    imports: collect_linked_import_bindings(&file.statements),
                    quote_modules: BTreeSet::new(),
                }))
            })
            .clone()
    })
}

#[derive(Clone, Default)]
struct LinkedScopeBindings {
    exports: LinkedExports,
    locals: LinkedExports,
    imports: HashMap<String, LinkedImportBinding>,
}

#[allow(clippy::too_many_arguments)]
fn linked_scope_bindings(
    statements: &[Statement],
    path: &Path,
    parent: &str,
    block_span: Option<Span>,
    file_statements: &[Statement],
    by_path: &HashMap<PathBuf, usize>,
    load: &mut LoadExports<'_>,
    namespaces: &mut LinkedNamespaceScopes,
) -> LinkedScopeBindings {
    let locals = build_linked_locals(
        statements,
        path,
        parent,
        block_span,
        file_statements,
        by_path,
        load,
        namespaces,
    );
    let import_bindings = collect_linked_import_bindings(statements);
    let mut direct = BTreeMap::new();
    let mut reexports = Vec::new();
    let mut star_exports = Vec::new();
    let mut namespace_reexports = Vec::new();
    for statement in statements {
        let StatementKind::Export(export) = &statement.kind else {
            continue;
        };
        match &export.kind {
            ExportKind::Declaration(declaration) => {
                for (name, _, _) in declaration_export_names(declaration) {
                    if let Some(export) = locals.get(&name).cloned() {
                        merge_linked_export(&mut direct, name, export);
                    }
                }
            }
            ExportKind::DefaultDeclaration(declaration) => {
                let export = declaration_export_names(declaration)
                    .first()
                    .map(|(name, _, _)| name.clone())
                    .and_then(|name| locals.get(&name).cloned())
                    .or_else(|| {
                        linked_export_for_declaration(
                            declaration,
                            path,
                            parent,
                            "default",
                            file_statements,
                            by_path,
                            load,
                            namespaces,
                        )
                    })
                    .or_else(|| {
                        Some(LinkedExport {
                            value: Some(LinkedValue::Variable {
                                kind: VariableKind::Const,
                                type_node: None,
                                initializer: None,
                            }),
                            ty: None,
                            namespace: None,
                            origin: Some(linked_origin(path, "default")),
                        })
                    });
                if let Some(export) = export {
                    merge_linked_export(&mut direct, "default".to_owned(), export);
                }
            }
            ExportKind::DefaultExpression(expression) => {
                merge_linked_export(
                    &mut direct,
                    "default".to_owned(),
                    LinkedExport {
                        value: Some(LinkedValue::Expression(expression.clone())),
                        ty: None,
                        namespace: None,
                        origin: Some(linked_origin(path, "default")),
                    },
                );
            }
            ExportKind::Named {
                is_type_only,
                specifiers,
                source,
            } => {
                for specifier in specifiers {
                    let local = module_export_name(&specifier.local);
                    let exported = specifier
                        .exported
                        .as_ref()
                        .map_or_else(|| local.clone(), module_export_name);
                    let type_only = *is_type_only || specifier.is_type_only;
                    if let Some(source) = source {
                        reexports.push(LinkedReexport {
                            source: source.value.clone(),
                            imported: local,
                            exported,
                            type_only,
                        });
                    } else if let Some(mut export) = locals.get(&local).cloned() {
                        if type_only {
                            export.retain_types();
                        }
                        merge_linked_export(&mut direct, exported, export);
                    } else if let Some(binding) = import_bindings.get(&local) {
                        if binding.namespace {
                            namespace_reexports.push(LinkedNamespaceReexport {
                                source: binding.source.clone(),
                                exported,
                                type_only: type_only || binding.type_only,
                            });
                        } else {
                            reexports.push(LinkedReexport {
                                source: binding.source.clone(),
                                imported: binding.imported.clone(),
                                exported,
                                type_only: type_only || binding.type_only,
                            });
                        }
                    }
                }
            }
            ExportKind::All {
                is_type_only,
                namespace,
                source,
            } => {
                if let Some(namespace) = namespace {
                    namespace_reexports.push(LinkedNamespaceReexport {
                        source: source.value.clone(),
                        exported: module_export_name(namespace),
                        type_only: *is_type_only,
                    });
                } else {
                    star_exports.push(LinkedStarExport {
                        source: source.value.clone(),
                        type_only: *is_type_only,
                    });
                }
            }
        }
    }
    let mut exports = direct;
    for reexport in reexports {
        let target_exports = load(&reexport.source);
        let Some(mut export) = target_exports.get(&reexport.imported).cloned() else {
            continue;
        };
        if reexport.type_only {
            export.retain_types();
            if !export.has_type() {
                continue;
            }
        }
        merge_linked_export(&mut exports, reexport.exported, export);
    }

    for namespace in namespace_reexports {
        let mut members = load(&namespace.source);
        if namespace.type_only {
            let mut linked = LinkedNamespace { members };
            linked.retain_types();
            members = linked.members;
        }
        let canonical_origin = linked_namespace_reexport_origin(path, &namespace.source, by_path)
            .unwrap_or_else(|| linked_origin(path, &namespace.exported));
        let export = LinkedExport {
            value: (!namespace.type_only).then_some(LinkedValue::Namespace),
            ty: Some(LinkedType::Namespace(LinkedNamespace {
                members: members.clone(),
            })),
            namespace: Some(LinkedNamespace { members }),
            origin: Some(canonical_origin),
        };
        merge_linked_export(&mut exports, namespace.exported.clone(), export);
    }

    let mut contributions = BTreeMap::<String, Vec<LinkedExport>>::new();
    for star in star_exports {
        for (name, mut export) in load(&star.source) {
            if name == "default" {
                continue;
            }
            if star.type_only {
                export.retain_types();
            }
            contributions.entry(name).or_default().push(export);
        }
    }
    for (name, candidates) in contributions {
        let mut result = exports.remove(&name).unwrap_or_default();
        if result.value.is_none() {
            if let Some(candidate) = unique_star_export(&candidates, false) {
                result.value = candidate.value.clone();
                result.origin.clone_from(&candidate.origin);
                if result.namespace.is_none() {
                    result.namespace.clone_from(&candidate.namespace);
                }
            }
        }
        if result.ty.is_none() {
            if let Some(candidate) = unique_star_export(&candidates, true) {
                result.ty = candidate.ty.clone();
                if result.namespace.is_none() {
                    result.namespace.clone_from(&candidate.namespace);
                }
                if result.origin.is_none() {
                    result.origin.clone_from(&candidate.origin);
                }
            }
        }
        if result.value.is_some() || result.ty.is_some() {
            exports.insert(name, result);
        }
    }
    LinkedScopeBindings {
        exports,
        locals,
        imports: import_bindings,
    }
}

fn collect_linked_import_bindings(
    statements: &[Statement],
) -> HashMap<String, LinkedImportBinding> {
    let mut bindings = HashMap::new();
    for statement in statements {
        let StatementKind::Import(import) = &statement.kind else {
            continue;
        };
        if let Some(default_import) = &import.default_import {
            bindings
                .entry(default_import.name.clone())
                .or_insert_with(|| LinkedImportBinding {
                    source: import.source.value.clone(),
                    imported: "default".to_owned(),
                    type_only: import.is_type_only,
                    namespace: false,
                });
        }
        if let Some(namespace_import) = &import.namespace_import {
            bindings
                .entry(namespace_import.name.clone())
                .or_insert_with(|| LinkedImportBinding {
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
            bindings
                .entry(local)
                .or_insert_with(|| LinkedImportBinding {
                    source: import.source.value.clone(),
                    imported,
                    type_only: import.is_type_only || specifier.is_type_only,
                    namespace: false,
                });
        }
    }
    bindings
}

fn unique_star_export(candidates: &[LinkedExport], type_only: bool) -> Option<&LinkedExport> {
    fn origin(export: &LinkedExport, type_only: bool) -> Option<&str> {
        if type_only {
            if let Some(canonical) = export.ty.as_ref().and_then(LinkedType::canonical) {
                return Some(canonical);
            }
        }
        export.origin.as_deref()
    }
    let mut matching = candidates.iter().filter(|candidate| {
        if type_only {
            candidate.ty.is_some()
        } else {
            candidate.value.is_some()
        }
    });
    let first = matching.next()?;
    matching
        .all(|candidate| origin(candidate, type_only) == origin(first, type_only))
        .then_some(first)
}

fn module_export_maps<T: Clone + Default>(
    count: usize,
    build: impl Fn(usize, &mut dyn FnMut(usize) -> T) -> T,
) -> Vec<T> {
    fn visit<T: Clone + Default>(
        index: usize,
        build: &impl Fn(usize, &mut dyn FnMut(usize) -> T) -> T,
        cache: &mut HashMap<usize, T>,
        active: &mut HashSet<usize>,
        cycles: &mut usize,
    ) -> T {
        if let Some(exports) = cache.get(&index) {
            return exports.clone();
        }
        if !active.insert(index) {
            *cycles += 1;
            return T::default();
        }
        let before = *cycles;
        let exports = build(index, &mut |target| {
            visit(target, build, cache, active, cycles)
        });
        active.remove(&index);
        if before == *cycles {
            cache.insert(index, exports.clone());
        }
        exports
    }
    let mut cache = HashMap::new();
    let mut active = HashSet::new();
    let mut cycles = 0;
    (0..count)
        .map(|index| visit(index, &build, &mut cache, &mut active, &mut cycles))
        .collect()
}

pub(crate) fn build_linked_project_from_asts(files: &[(PathBuf, SourceFile)]) -> LinkedProject {
    let by_path = files
        .iter()
        .enumerate()
        .map(|(index, (path, _))| (normalize_path(path), index))
        .collect();
    let standard_exports = std::cell::OnceCell::new();
    let bindings = module_export_maps::<Rc<(LinkedScopeBindings, LinkedNamespaceScopes)>>(
        files.len(),
        |index, load| {
            let (path, file) = &files[index];
            let mut namespaces = LinkedNamespaceScopes::default();
            let bindings = linked_scope_bindings(
                &file.statements,
                path,
                "",
                None,
                &file.statements,
                &by_path,
                &mut |source| {
                    if source == "std" {
                        return standard_exports.get_or_init(linked_std_exports).clone();
                    }
                    if source == "std/operator" {
                        return standard_declaration_module(source)
                            .map(|module| module.exports.clone())
                            .unwrap_or_default();
                    }
                    resolve_module_index(path, source, &by_path)
                        .map(&mut *load)
                        .map(|bindings| bindings.0.exports.clone())
                        .unwrap_or_default()
                },
                &mut namespaces,
            );
            Rc::new((bindings, namespaces))
        },
    );
    let mut linked_modules = BTreeMap::new();
    for ((path, file), bindings) in files.iter().zip(bindings) {
        let path = normalize_path(path);
        let (bindings, namespace_scopes) = Rc::unwrap_or_clone(bindings);
        linked_modules.insert(
            path.clone(),
            Rc::new(LinkedModule {
                path,
                exports: bindings.exports,
                initialization_errors: Vec::new(),
                locals: bindings.locals,
                namespace_scopes,
                imports: bindings.imports,
                quote_modules: file.quote_modules.clone(),
            }),
        );
    }
    let mut project = LinkedProject {
        modules: linked_modules,
        ..LinkedProject::default()
    };
    let contexts = files
        .iter()
        .filter_map(|(path, file)| {
            let imports = project.import_bindings(path, file);
            (!imports.named.is_empty() || !imports.namespaces.is_empty())
                .then(|| (normalize_path(path), (&file.statements[..], imports)))
        })
        .collect::<HashMap<_, _>>();
    if !contexts.is_empty() {
        let mut rules = HashMap::new();
        for module in project.modules.values_mut() {
            resolve_linked_annotation_rules(
                &mut Rc::make_mut(module).exports,
                &contexts,
                &mut rules,
            );
        }
    }
    project
}

fn resolve_linked_annotation_rules(
    exports: &mut LinkedExports,
    contexts: &HashMap<PathBuf, (&[Statement], LinkedImportEnvironment)>,
    rules: &mut HashMap<String, crate::annotations::UserAnnotationRule>,
) {
    for export in exports.values_mut() {
        if let Some(LinkedValue::Annotation(annotation)) = &mut export.value {
            let identity = &annotation.rule.identity;
            if let Some((path, _)) = identity.rsplit_once("::") {
                if let Some((statements, imports)) = contexts.get(Path::new(path)) {
                    annotation.rule = rules
                        .entry(identity.clone())
                        .or_insert_with(|| {
                            let mut rule = crate::annotations::annotation_rule_from_declaration(
                                &annotation.declaration,
                                statements,
                                Some(imports),
                            );
                            rule.identity.clone_from(identity);
                            rule
                        })
                        .clone();
                }
            }
        }
        if let Some(namespace) = &mut export.namespace {
            resolve_linked_annotation_rules(&mut namespace.members, contexts, rules);
        }
    }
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
struct RuntimeBindingKey {
    module: usize,
    name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModuleEvaluationState {
    NotStarted,
    VisitingDependencies,
    Evaluating,
    Evaluated,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum InitializationBinding {
    Module(RuntimeBindingKey),
    Local(usize, String),
}

#[derive(Clone, PartialEq, Eq)]
enum InitializationValue {
    ImportPromise(usize),
    Constructor(Rc<InitializationClass>),
}

#[derive(PartialEq, Eq)]
struct InitializationClass {
    module: usize,
    span: Span,
    scopes: Vec<Rc<InitializationScope>>,
    members: Vec<ClassMember>,
    derived: bool,
    base: Option<Rc<InitializationClass>>,
}

#[derive(PartialEq, Eq)]
struct InitializationScope {
    id: usize,
    names: HashSet<String>,
    imports: ModuleRuntimeImports,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ModuleWaitEdge {
    from: usize,
    to: usize,
    span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NamedRuntimeImport {
    target: usize,
    imported: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ModuleRuntimeImports {
    named: HashMap<String, NamedRuntimeImport>,
    namespaces: HashMap<String, usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ModuleTdzDiagnosticKey {
    path: PathBuf,
    span: Span,
    binding_module: usize,
    binding_name: String,
}

struct ModuleInitializationAnalyzer<'a> {
    modules: &'a [ProjectModuleNode],
    by_path: &'a HashMap<PathBuf, usize>,
    exports: &'a [BTreeMap<String, NamespaceCandidate>],
    runtime_imports: Vec<ModuleRuntimeImports>,
    runtime_dependencies: Vec<Vec<usize>>,
    local_scopes: Vec<Rc<InitializationScope>>,
    next_scope: usize,
    evaluation_states: Vec<ModuleEvaluationState>,
    initialized_bindings: Vec<HashSet<String>>,
    diagnostics: Vec<ProjectDiagnostic>,
    seen: HashSet<ModuleTdzDiagnosticKey>,
    suspensions: usize,
    flow: InitializationFlow,
    definite: bool,
    active_calls: HashSet<(usize, Span)>,
    current_constructor: Option<Rc<InitializationClass>>,
    call_suspension_limit: Option<usize>,
    binding_values: HashMap<InitializationBinding, InitializationValue>,
    wait_edges: HashSet<ModuleWaitEdge>,
    wait_collectors: Vec<HashSet<ModuleWaitEdge>>,
}

impl<'a> ModuleInitializationAnalyzer<'a> {
    fn new(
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

    fn analyze(mut self) -> Vec<ProjectDiagnostic> {
        let roots = module_entries(&self.runtime_dependencies);
        for root in roots {
            self.reset_evaluation();
            self.visit_module(root);
        }
        self.report_initialization_deadlocks();
        self.diagnostics
    }

    fn runtime_dependency_order(&self, module: usize) -> Vec<usize> {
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

    fn dependency_target(&self, module: usize, specifier: &str) -> Option<usize> {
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

    fn collect_runtime_imports(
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

    fn dynamic_import_target(&self, module: usize, span: Span) -> Option<usize> {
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

    fn initialization_binding(&self, module: usize, name: &str) -> Option<InitializationBinding> {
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

    fn binding_value(&self, module: usize, name: &str) -> Option<InitializationValue> {
        self.binding_values
            .get(&self.initialization_binding(module, name)?)
            .cloned()
    }

    fn set_binding_value(&mut self, module: usize, name: &str, value: Option<InitializationValue>) {
        let Some(key) = self.initialization_binding(module, name) else {
            return;
        };
        if let Some(value) = value {
            self.binding_values.insert(key, value);
        } else {
            self.binding_values.remove(&key);
        }
    }

    fn assign_binding_value(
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

    fn record_top_level_await(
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

    fn commit_wait_edges(&mut self, edges: Vec<ModuleWaitEdge>) {
        if let Some(collector) = self.wait_collectors.last_mut() {
            collector.extend(edges);
        } else {
            self.wait_edges.extend(edges);
        }
    }

    fn report_initialization_deadlocks(&mut self) {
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

    fn reset_evaluation(&mut self) {
        self.binding_values.clear();
        self.evaluation_states = vec![ModuleEvaluationState::NotStarted; self.modules.len()];
        self.initialized_bindings = vec![HashSet::new(); self.modules.len()];
    }

    fn visit_module(&mut self, module: usize) {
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

    fn execute_path(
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

    fn execute_branch(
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

    fn execute_on_completion(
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

    fn execute_conditional(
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

    fn execute_statements(&mut self, module: usize, statements: &[Statement]) {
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

    fn hoisted_function_bindings(&self, module: usize) -> Vec<String> {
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

    fn execute_statement(&mut self, module: usize, statement: &Statement) {
        self.execute_on_completion(InitializationFlow::NORMAL, |analyzer| {
            analyzer.execute_statement_kind(module, statement);
        });
    }

    fn execute_statement_kind(&mut self, module: usize, statement: &Statement) {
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

    fn execute_variable(&mut self, module: usize, variable: &VariableStatement) {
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

    fn execute_for(&mut self, module: usize, loop_statement: &ForStatement) {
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

    fn execute_pretested_loop(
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

    fn execute_for_each(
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

    fn execute_for_each_iteration(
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

    fn execute_try(&mut self, module: usize, try_statement: &TryStatement) {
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

    fn execute_scope(&mut self, module: usize, statements: &[Statement]) {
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

    fn push_scope(&mut self, names: HashSet<String>, imports: ModuleRuntimeImports) {
        self.local_scopes.push(Rc::new(InitializationScope {
            id: self.next_scope,
            names,
            imports,
        }));
        self.next_scope += 1;
    }

    fn pop_scope(&mut self) {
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

    fn execute_export(&mut self, module: usize, export: &ExportDeclaration) {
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

    fn execute_class(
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

    fn with_class_scope(&mut self, class: &InitializationClass, execute: impl FnOnce(&mut Self)) {
        let caller_scopes = std::mem::replace(&mut self.local_scopes, class.scopes.clone());
        execute(self);
        self.local_scopes = caller_scopes;
    }

    fn execute_instance_fields(&mut self, class: &InitializationClass) {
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

    fn execute_constructor(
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

    fn execute_super_constructor(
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

    fn initialize_binding(&mut self, module: usize, name: &str) {
        if self.definite && self.flow == InitializationFlow::NORMAL && self.local_scopes.is_empty()
        {
            self.initialized_bindings[module].insert(name.to_owned());
        }
    }

    fn check_definite_expression(&mut self, module: usize, expression: &Expression) {
        self.evaluate_expression(module, expression);
    }

    fn evaluate_expression(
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

    fn execute_expression_kind(
        &mut self,
        module: usize,
        expression: &Expression,
    ) -> Option<InitializationValue> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                self.check_identifier_read(module, identifier, identifier.span);
                return self.binding_value(module, &identifier.name);
            }
            ExpressionKind::NumberLiteral(_)
            | ExpressionKind::BigIntLiteral(_)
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

    fn execute_match_arms(&mut self, module: usize, match_expression: &MatchExpression) {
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

    fn execute_call(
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

    fn check_definite_call(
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

    fn execute_callable_body(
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

    fn execute_callable(&mut self, is_async: bool, body: impl FnOnce(&mut Self)) {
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

    fn execute_parameters(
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

    fn local_function_declaration(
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

    fn imports_for_name(&self, module: usize, name: &str) -> Option<&ModuleRuntimeImports> {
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

    fn namespace_import_name<'b>(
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

    fn namespace_member_binding(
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

    fn check_namespace_member(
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

    fn check_identifier_read(&mut self, module: usize, identifier: &Identifier, span: Span) {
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

    fn check_binding_read(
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

    fn resolve_export_binding(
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

    fn resolve_export_binding_inner(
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

    fn resolve_local_value_binding(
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

fn statements_contain_top_level_await(statements: &[Statement]) -> bool {
    statements.iter().any(statement_contains_top_level_await)
}

fn definite_boolean(expression: &Expression) -> Option<bool> {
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

fn initialization_literal(expression: &Expression) -> Option<crate::annotations::ConstantValue> {
    use crate::annotations::{parse_bigint_literal, parse_number_literal, ConstantValue};

    match &expression.kind {
        ExpressionKind::NumberLiteral(text) => {
            parse_number_literal(text).map(ConstantValue::Number)
        }
        ExpressionKind::BigIntLiteral(text) => {
            parse_bigint_literal(text).map(ConstantValue::BigInt)
        }
        ExpressionKind::StringLiteral(string) => {
            Some(ConstantValue::String(string.value.as_str().into()))
        }
        ExpressionKind::NullLiteral => Some(ConstantValue::Null),
        ExpressionKind::UndefinedLiteral => Some(ConstantValue::Undefined),
        ExpressionKind::Parenthesized(inner) => initialization_literal(inner),
        ExpressionKind::Unary {
            operator: UnaryOperator::Negate,
            operand,
        } => match initialization_literal(operand)? {
            ConstantValue::Number(number) => Some(ConstantValue::Number(-number)),
            ConstantValue::BigInt(number) => Some(ConstantValue::BigInt(-number)),
            _ => None,
        },
        _ => definite_boolean(expression).map(ConstantValue::Boolean),
    }
}

fn definite_pattern_match(
    pattern: &Pattern,
    subject: Option<&crate::annotations::ConstantValue>,
) -> Option<bool> {
    use crate::annotations::{
        constant_matches_pattern_literal, parse_bigint_literal, parse_number_literal,
    };

    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Binding(_) => Some(true),
        PatternKind::Literal(literal) => {
            let comparable = match literal {
                PatternLiteral::Number(text) => parse_number_literal(text).is_some(),
                PatternLiteral::BigInt(text) => parse_bigint_literal(text).is_some(),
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

fn statement_contains_top_level_await(statement: &Statement) -> bool {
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

fn for_initializer_contains_top_level_await(initializer: &ForInitializer) -> bool {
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

fn for_each_binding_contains_top_level_await(binding: &ForEachBinding) -> bool {
    match binding {
        ForEachBinding::Variable(variable) => variable
            .declarations
            .iter()
            .any(|declaration| binding_pattern_contains_top_level_await(&declaration.pattern)),
        ForEachBinding::Expression(expression) => expression_contains_top_level_await(expression),
    }
}

fn binding_pattern_contains_top_level_await(pattern: &BindingPattern) -> bool {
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

fn class_contains_top_level_await(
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

fn expression_contains_top_level_await(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Await(_) => true,
        ExpressionKind::Identifier(_)
        | ExpressionKind::NumberLiteral(_)
        | ExpressionKind::BigIntLiteral(_)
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

fn default_declaration_binding_name(statement: &Statement) -> Option<String> {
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

pub fn normalize_project_path(path: &Path) -> PathBuf {
    normalize_path(path)
}

struct ModuleResolver<'a> {
    modules: &'a [ProjectModule],
    by_path: &'a HashMap<PathBuf, usize>,
    invalid_paths: HashSet<&'a Path>,
    diagnostics: &'a mut Vec<ProjectDiagnostic>,
    exports: &'a [BTreeMap<String, NamespaceCandidate>],
    namespace_imports: HashMap<PathBuf, HashMap<String, NamespaceImportBinding>>,
    public_namespace_imports: HashMap<PathBuf, Vec<ModuleNamespaceImport>>,
    dependencies: HashMap<PathBuf, ModuleDependencies>,
    source_cache: HashMap<(PathBuf, String, Span), ModuleDependencyTarget>,
    static_paths: ConstantStrings<'a>,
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

    fn check_reexports(&mut self, module: &ProjectModule, index: &ModuleIndex) {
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

    fn collect_static_dependencies(&mut self, module: &ProjectModule, index: &ModuleIndex) {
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

    fn imports_only_macros(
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

    fn is_macro_export(&self, target: &ModuleDependencyTarget, source: &str, name: &str) -> bool {
        if let Some(index) = self.target_index(target) {
            return export_is_macro(&self.exports[index], name);
        }
        *target == ModuleDependencyTarget::StandardLibrary
            && crate::stdlib::export(source, name)
                .is_some_and(|export| export.kind.is_builtin_macro())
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

    fn namespace_receiver_is_module(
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

    fn visit_statements(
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
                    if let Some(member_type) = &member.member_type {
                        self.visit_type_node(module, member_type, bindings);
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
                self.visit_expression(module, expression, bindings, true);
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

    fn lookup_export(&self, module: usize, name: &str, type_only: bool) -> ExportLookup<'_> {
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
struct NamespaceCandidate {
    values: Vec<ExportIdentity>,
    types: Vec<ExportIdentity>,
    allows_plain_type_import: bool,
}

impl NamespaceCandidate {
    fn standard(specifier: &str, export: &crate::stdlib::StdExport) -> Self {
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

    fn add(&mut self, kinds: ExportKinds, identity: &ExportIdentity) {
        if kinds.has_value() && !self.values.contains(identity) {
            self.values.push(identity.clone());
        }
        if kinds.has_type() && !self.types.contains(identity) {
            self.types.push(identity.clone());
        }
    }

    fn merge(&mut self, other: Self) {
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

    fn retain_types(&mut self) {
        self.values.clear();
        self.allows_plain_type_import = false;
    }

    fn is_empty(&self) -> bool {
        self.values.is_empty() && self.types.is_empty()
    }
}

fn export_is_macro(exports: &BTreeMap<String, NamespaceCandidate>, name: &str) -> bool {
    exports
        .get(name)
        .is_some_and(|candidate| matches!(candidate.values.as_slice(), [origin] if origin.is_macro))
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
    let identities: HashMap<_, _> = ["std", "std/collections", "std/ast"]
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

fn namespace_exports_for_module<'a>(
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

fn resolve_module_index(
    from: &Path,
    specifier: &str,
    by_path: &HashMap<PathBuf, usize>,
) -> Option<usize> {
    let path = resolve_module_path(from, specifier, by_path)?;
    by_path.get(&path).copied()
}

fn resolve_module_path(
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

fn namespace_path(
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

fn build_module_index(file: &SourceFile, module_path: &Path) -> ModuleIndex {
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

fn resolve_pending_local_reexports(index: &mut ModuleIndex, module_path: &Path) {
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

fn collect_import_bindings(imports: &[ImportDeclaration]) -> HashMap<String, ImportBinding> {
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

fn merge_namespace_declaration_exports(index: &mut ModuleIndex, file: &SourceFile) {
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

fn insert_direct(index: &mut ModuleIndex, name: String, entry: ExportEntry) {
    index.direct.entry(name).or_default().push(entry);
}

fn index_export(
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

fn index_local_declaration(index: &mut ModuleIndex, statement: &Statement, module_path: &Path) {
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
            if enum_declaration
                .category(
                    !enum_declaration.annotations.is_empty()
                        && enum_declaration
                            .members
                            .iter()
                            .any(|member| member.member_type.is_some()),
                )
                .has_value()
            {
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

fn parameter_names(parameters: &[Parameter]) -> Vec<String> {
    parameters
        .iter()
        .flat_map(|parameter| binding_names(&parameter.pattern))
        .map(|(name, _)| name)
        .collect()
}

fn pattern_names(pattern: &Pattern) -> Vec<String> {
    let mut names = Vec::new();
    collect_pattern_names(pattern, &mut names);
    names
}

fn collect_pattern_names(pattern: &Pattern, names: &mut Vec<String>) {
    match &pattern.kind {
        PatternKind::Binding(identifier)
        | PatternKind::Type {
            binding: Some(identifier),
            ..
        } => names.push(identifier.name.clone()),
        PatternKind::Or(alternatives) => {
            if let Some(alternative) = alternatives.first() {
                collect_pattern_names(alternative, names);
            }
        }
        PatternKind::Array(array) => {
            for element in &array.elements {
                collect_pattern_names(element, names);
            }
        }
        PatternKind::Enum { payload, .. } => {
            if let Some(payload) = payload {
                for element in payload {
                    collect_pattern_names(element, names);
                }
            }
        }
        PatternKind::Rest(inner) => collect_pattern_names(inner, names),
        PatternKind::Wildcard
        | PatternKind::Hole
        | PatternKind::Literal(_)
        | PatternKind::SpecialConstant(_)
        | PatternKind::Type { binding: None, .. } => {}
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

fn strongly_connected_module_components(adjacency: &[Vec<usize>]) -> Vec<Vec<usize>> {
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

fn module_entries(dependencies: &[Vec<usize>]) -> Vec<usize> {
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

fn collect_global_extensions(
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

fn detect_global_extension_conflicts(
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
