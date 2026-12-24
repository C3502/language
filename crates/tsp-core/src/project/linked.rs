//! Project: linked.

use super::*;

pub(super) fn add_initialization_errors(errors: &mut Vec<TypeNode>, incoming: Vec<TypeNode>) {
    for error in incoming {
        if !errors.contains(&error) {
            errors.push(error);
        }
    }
}

pub(super) fn initialization_errors_equal(left: &[Vec<TypeNode>], right: &[Vec<TypeNode>]) -> bool {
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
    pub(super) modules: Vec<ProjectModuleNode>,
    pub(super) diagnostics: Vec<ProjectDiagnostic>,
    pub(super) parse_failures: Vec<ProjectParseFailure>,
    pub(super) global_extensions: Vec<GlobalInterfaceExtension>,
    pub(super) global_extension_conflicts: Vec<GlobalExtensionConflict>,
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
    pub(super) value: bool,
    pub(super) ty: bool,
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
pub(super) struct ExportEntry {
    pub(super) kinds: ExportKinds,
    pub(super) identity: ExportIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct ExportIdentity {
    pub(super) module: PathBuf,
    pub(super) span: Span,
    pub(super) is_macro: bool,
}

impl ExportIdentity {
    pub(super) fn declaration(module: &Path, span: Span, statement: &Statement) -> Self {
        Self {
            module: module.to_path_buf(),
            span,
            is_macro: matches!(&statement.kind, StatementKind::Macro(_)),
        }
    }
}

pub(super) fn namespace_export_identity(module: &Path) -> ExportIdentity {
    ExportIdentity {
        module: normalize_path(module),
        span: Span::empty(0),
        is_macro: false,
    }
}

pub(super) fn std_export_identity(
    specifier: &str,
    export: &crate::stdlib::StdExport,
) -> ExportIdentity {
    ExportIdentity {
        module: PathBuf::from(format!("<std:{specifier}:{}>", export.identity)),
        span: Span::empty(0),
        is_macro: export.kind.is_builtin_macro(),
    }
}

pub(super) fn std_export_kinds(export: &crate::stdlib::StdExport) -> ExportKinds {
    ExportKinds {
        value: export.has_value(),
        ty: export.has_type(),
    }
}

pub(super) fn std_namespace_export_identity(specifier: &str) -> ExportIdentity {
    ExportIdentity {
        module: PathBuf::from(format!("<std:{specifier}>")),
        span: Span::empty(0),
        is_macro: false,
    }
}

#[derive(Debug, Clone)]
pub(super) struct Reexport {
    pub(super) source: String,
    pub(super) imported: String,
    pub(super) exported: String,
    pub(super) type_only: bool,
    pub(super) span: Span,
}

#[derive(Debug, Clone)]
pub(super) struct PendingLocalReexport {
    pub(super) imported: String,
    pub(super) exported: String,
    pub(super) type_only: bool,
    pub(super) span: Span,
}

#[derive(Debug, Clone)]
pub(super) struct ImportBinding {
    pub(super) source: String,
    pub(super) imported: String,
    pub(super) type_only: bool,
    pub(super) namespace: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct LocalExport {
    pub(super) value: Option<ExportIdentity>,
    pub(super) ty: Option<ExportIdentity>,
}

#[derive(Debug, Clone)]
pub(super) struct StarExport {
    pub(super) source: String,
    pub(super) type_only: bool,
    pub(super) span: Span,
}

#[derive(Debug, Clone)]
pub(super) struct NamespaceReexport {
    pub(super) source: String,
    pub(super) exported: String,
    pub(super) span: Span,
    pub(super) type_only: bool,
}

pub(super) enum ExportLookup<'a> {
    Available,
    WrongKind,
    Ambiguous(&'a [ExportIdentity]),
    Missing,
}

#[derive(Debug, Clone, Default)]
pub(super) struct ModuleIndex {
    pub(super) direct: HashMap<String, Vec<ExportEntry>>,
    pub(super) reexports: Vec<Reexport>,
    pub(super) local_reexports: Vec<Reexport>,
    pub(super) pending_local_reexports: Vec<PendingLocalReexport>,
    pub(super) star_exports: Vec<StarExport>,
    pub(super) namespace_reexports: Vec<NamespaceReexport>,
    pub(super) locals: HashMap<String, LocalExport>,
    pub(super) imports: Vec<ImportDeclaration>,
}

#[derive(Debug)]
pub(super) struct ProjectModule {
    pub(super) path: PathBuf,
    pub(super) index: ModuleIndex,
    pub(super) file: SourceFile,
}

#[derive(Debug, Clone)]
pub(super) struct LinkedReexport {
    pub(super) source: String,
    pub(super) imported: String,
    pub(super) exported: String,
    pub(super) type_only: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct LinkedImportBinding {
    pub(crate) source: String,
    pub(crate) imported: String,
    pub(crate) type_only: bool,
    pub(super) namespace: bool,
}

#[derive(Debug, Clone)]
pub(super) struct LinkedStarExport {
    pub(super) source: String,
    pub(super) type_only: bool,
}

#[derive(Debug, Clone)]
pub(super) struct LinkedNamespaceReexport {
    pub(super) source: String,
    pub(super) exported: String,
    pub(super) type_only: bool,
}

pub(super) type LinkedExports = BTreeMap<String, LinkedExport>;
pub(super) type LoadExports<'a> = dyn FnMut(&str) -> LinkedExports + 'a;

#[derive(Debug, Clone)]
pub(super) struct LinkedNamespaceBlock {
    pub(super) span: Span,
    pub(super) origin: String,
    pub(super) locals: LinkedExports,
}

#[derive(Debug, Clone, Default)]
pub(super) struct LinkedNamespaceScopes {
    pub(super) blocks: Vec<LinkedNamespaceBlock>,
    pub(super) members: BTreeMap<String, LinkedNamespace>,
}

pub(super) fn linked_canonical(module_path: &Path, qualified: &str) -> String {
    if !qualified.contains('.')
        && crate::stdlib::PRELUDE_VALUES.contains(&qualified)
        && crate::ast::SourceFileKind::is_standard_library_index(module_path)
    {
        return core_std_origin(qualified);
    }
    format!("{}::{qualified}", normalize_path(module_path).display())
}

pub(crate) fn linked_origin(module_path: &Path, name: &str) -> String {
    linked_canonical(module_path, name)
}

pub(super) fn linked_namespace_origin(module_path: &Path) -> String {
    linked_canonical(module_path, "<namespace>")
}

pub(super) fn linked_std_namespace_origin(specifier: &str) -> String {
    format!("<std:{specifier}>::<namespace>")
}

pub(super) fn linked_std_exports() -> LinkedExports {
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
                                    ExpressionKind::IntLiteral(value.to_string())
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

pub(super) fn linked_namespace_reexport_origin(
    from: &Path,
    specifier: &str,
    by_path: &HashMap<PathBuf, usize>,
) -> Option<String> {
    if crate::stdlib::is_std_specifier(specifier) {
        return Some(linked_std_namespace_origin(specifier));
    }
    resolve_module_path(from, specifier, by_path).map(|path| linked_namespace_origin(&path))
}

pub(super) fn merge_linked_export(
    exports: &mut BTreeMap<String, LinkedExport>,
    name: String,
    export: LinkedExport,
) {
    exports
        .entry(name)
        .and_modify(|existing| existing.merge(export.clone()))
        .or_insert(export);
}

pub(super) fn linked_enum_category(
    declaration: &EnumDeclaration,
    _module: &Path,
    _statements: &[Statement],
    _load: &mut LoadExports<'_>,
) -> EnumCategory {
    declaration.category()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn linked_export_for_declaration(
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
            value: Some(LinkedValue::Functions(vec![function.clone()])),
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

pub(super) fn linked_namespace_declaration(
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
pub(super) fn add_linked_declaration(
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
pub(super) fn build_linked_locals(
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
    [
        "std",
        "std/types",
        "std/collections",
        "std/async",
        "std/math",
        "std/time",
        "std/encoding",
        "std/ast",
        "std/process",
    ]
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

pub(super) fn use_standard_export_identity(export: &mut LinkedExport, identity: &str) {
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

pub(super) fn align_standard_export_contract(
    export: &mut LinkedExport,
    specifier: &str,
    name: &str,
) {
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
        static TYPES: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static OPERATOR: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static COLLECTIONS: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static ASYNC: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static MATH: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static TIME: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static ENCODING: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static AST: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
        static PROCESS: std::cell::OnceCell<Option<Rc<LinkedModule>>> = const { std::cell::OnceCell::new() };
    }
    let slot = match specifier {
        "std" => &CORE,
        "std/types" => &TYPES,
        "std/operator" => &OPERATOR,
        "std/collections" => &COLLECTIONS,
        "std/async" => &ASYNC,
        "std/math" => &MATH,
        "std/time" => &TIME,
        "std/encoding" => &ENCODING,
        "std/ast" => &AST,
        "std/process" => &PROCESS,
        _ => return None,
    };
    slot.with(|module| {
        module
            .get_or_init(|| {
                let source = crate::stdlib_sources::source(specifier)?;
                let file = crate::parse_syntax_with_kind(
                    source,
                    if specifier == "std" {
                        SourceFileKind::StandardLibrary
                    } else {
                        SourceFileKind::Declaration
                    },
                )
                .ok()?;
                let path = if specifier == "std" {
                    PathBuf::from(CORE_STD_DECLARATION_PATH)
                } else {
                    PathBuf::from(format!("<std:{specifier}>"))
                };
                let mut namespace_scopes = LinkedNamespaceScopes::default();
                let mut exports = build_linked_locals(
                    &file.statements,
                    &path,
                    "",
                    None,
                    &file.statements,
                    &HashMap::new(),
                    &mut |_| BTreeMap::new(),
                    &mut namespace_scopes,
                );
                if matches!(specifier, "std/collections" | "std/async" | "std/types") {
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
                    namespace_scopes,
                    imports: collect_linked_import_bindings(&file.statements),
                    quote_modules: BTreeSet::new(),
                }))
            })
            .clone()
    })
}

#[derive(Clone, Default)]
pub(super) struct LinkedScopeBindings {
    pub(super) exports: LinkedExports,
    pub(super) locals: LinkedExports,
    pub(super) imports: HashMap<String, LinkedImportBinding>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn linked_scope_bindings(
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

pub(super) fn collect_linked_import_bindings(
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

pub(super) fn unique_star_export(
    candidates: &[LinkedExport],
    type_only: bool,
) -> Option<&LinkedExport> {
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

pub(super) fn module_export_maps<T: Clone + Default>(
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

pub(super) fn resolve_linked_annotation_rules(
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
