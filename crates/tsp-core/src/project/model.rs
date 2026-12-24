//! Project: model.

use super::*;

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

    pub(super) fn type_reference(&self, suffix: &[String]) -> Option<LinkedType> {
        let mut export = self;
        for segment in suffix {
            export = export.namespace.as_ref()?.members.get(segment)?;
        }
        export.ty.clone()
    }

    pub(super) fn retain_types(&mut self) {
        self.value = None;
        if let Some(LinkedType::Namespace(namespace)) = &mut self.ty {
            namespace.retain_types();
        }
        if let Some(namespace) = &mut self.namespace {
            namespace.retain_types();
        }
    }

    pub(super) fn merge(&mut self, incoming: LinkedExport) {
        if self.value.is_none() && incoming.value.is_some() {
            self.origin.clone_from(&incoming.origin);
        }
        match (&mut self.value, incoming.value) {
            (Some(LinkedValue::Functions(existing)), Some(LinkedValue::Functions(incoming))) => {
                for function in incoming {
                    if !existing.contains(&function) {
                        existing.push(function);
                    }
                }
            }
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
    pub(super) fn merge(&mut self, incoming: LinkedNamespace) {
        for (name, export) in incoming.members {
            self.members
                .entry(name)
                .and_modify(|existing| existing.merge(export.clone()))
                .or_insert(export);
        }
    }

    pub(super) fn retain_types(&mut self) {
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
    Functions(Vec<FunctionDeclaration>),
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
    Int(String),
    String(String),
    Boolean(bool),
    Float(String),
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
    Int,
    String,
    Float,
    Symbol,
    Null,
    Undefined,
    Literal(LinkedSemanticLiteral),
    Enum(String),
    GenericEnum {
        name: String,
        arguments: Vec<LinkedSemanticType>,
    },
    EnumMember {
        enum_name: String,
        member: String,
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
pub(super) struct LinkedSemanticTable {
    pub(super) exports: HashMap<String, LinkedExportSemantic>,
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
    pub(super) namespace_scopes: LinkedNamespaceScopes,
    pub(super) imports: HashMap<String, LinkedImportBinding>,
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
    pub(super) modules: BTreeMap<PathBuf, Rc<LinkedModule>>,
    pub(super) semantics: Rc<RefCell<LinkedSemanticTable>>,
    pub(super) module_expression_strings: Rc<HashMap<PathBuf, ModuleExpressionStrings>>,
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

    pub(super) fn import_bindings(
        &self,
        current: &Path,
        file: &SourceFile,
    ) -> LinkedImportEnvironment {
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

    pub(super) fn replace_module_initialization_errors(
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
