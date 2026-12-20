use crate::annotations::{
    collect_binding_names, declared_value_bindings, index_utf16_string, push_cooked_utf16_quasi,
    BuiltinMacro, Utf16String,
};
use crate::ast::*;
use crate::diagnostic::{Diagnostic, DiagnosticSeverity};
use crate::evaluation::{CastBindings, EvalArray};
use crate::project::EvaluatorTypeOrigin;
use crate::span::Span;
use num_traits::ToPrimitive;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_EXPANSION_DEPTH: usize = 64;
const MAX_EXECUTION_STEPS: usize = 100_000;
const MAX_MACRO_CALL_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroModule {
    pub specifier: String,
    pub source: String,
    /// The module that contains the import edge. Context-aware modules use
    /// this path to disambiguate equal relative specifiers.
    pub importer_path: Option<PathBuf>,
    /// The canonical module path reached by `specifier` from `importer_path`.
    pub resolved_path: Option<PathBuf>,
}

impl MacroModule {
    pub fn new(specifier: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            specifier: specifier.into(),
            source: source.into(),
            importer_path: None,
            resolved_path: None,
        }
    }

    /// Creates a module registered for one relative import edge.
    ///
    /// Unlike [`MacroModule::new`], the specifier is resolved in the context
    /// of `importer_path`, so different project directories can use the same
    /// relative specifier for different modules.
    pub fn with_context(
        specifier: impl Into<String>,
        source: impl Into<String>,
        importer_path: impl Into<PathBuf>,
        resolved_path: impl Into<PathBuf>,
    ) -> Self {
        Self {
            specifier: specifier.into(),
            source: source.into(),
            importer_path: Some(importer_path.into()),
            resolved_path: Some(resolved_path.into()),
        }
    }
}

#[derive(Debug, Clone)]
struct LoadedModule {
    specifier: String,
    path: Option<PathBuf>,
    source: String,
    source_file: SourceFile,
    resolved_imports: HashMap<String, usize>,
    report_load_errors: bool,
}

#[derive(Debug, Clone)]
struct StaticModuleEdge {
    specifier: String,
    span: Span,
}

#[derive(Debug, Clone)]
pub struct MacroExpansion {
    pub source_file: SourceFile,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct MacroReference {
    module: usize,
    name: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImportBinding {
    Builtin(BuiltinFunction),
    AstFactoryMethod(&'static str),
    StdEnum(&'static str),
    PreludeClass(&'static str),
    Macro(MacroReference),
    Function(MacroReference),
    Namespace(usize),
    StdNamespace(&'static str),
    Unknown,
}

const AST_ABSTRACT_FACTORY_NAMES: &[&str] = &[
    "Node",
    "Statement",
    "Declaration",
    "IterationStatement",
    "ClassMember",
    "InterfaceMember",
    "Expression",
    "Literal",
    "TypeNode",
    "Pattern",
    "BindingPattern",
    "SourceFile",
];

const AST_ENUM_NAMES: &[&str] = &[
    "DiagnosticSeverity",
    "AccessModifier",
    "VariableKind",
    "UnaryOperator",
    "UpdateOperator",
    "BinaryOperator",
    "AssignmentOperator",
    "KeywordTypeKind",
    "FloatConstantKind",
];

fn ast_factory_name(name: &str) -> Option<&'static str> {
    if name == "Diagnostic" {
        return Some("Diagnostic");
    }
    if !crate::ast::is_ast_node_type_name(name) || AST_ABSTRACT_FACTORY_NAMES.contains(&name) {
        return None;
    }
    crate::ast::AST_NODE_TYPE_NAMES
        .iter()
        .copied()
        .find(|candidate| *candidate == name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BuiltinFunction {
    AstFactory(&'static str),
    UseMacroContext,
}

impl BuiltinFunction {
    fn from_ast_name(name: &str) -> Option<Self> {
        match name {
            "useMacroContext" => Some(Self::UseMacroContext),
            _ => ast_factory_name(name).map(Self::AstFactory),
        }
    }
}

#[derive(Debug, Clone)]
struct ModuleInfo {
    specifier: String,
    path: Option<PathBuf>,
    source: String,
    source_file: SourceFile,
    macros: Vec<MacroDeclaration>,
    macro_names: HashMap<String, usize>,
    functions: Vec<FunctionDeclaration>,
    function_names: HashMap<String, usize>,
    value_bindings: HashSet<String>,
    types: CastBindings,
    resolved_imports: HashMap<String, usize>,
    exports: HashMap<String, ImportBinding>,
    imports: HashMap<String, ImportBinding>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct MacroTypeBindings {
    named: HashMap<String, Option<&'static str>>,
    aliases: HashMap<String, TypeAliasDeclaration>,
    namespaces: HashMap<String, String>,
    reexports: HashMap<String, std::rc::Rc<HashMap<String, EvaluatorTypeOrigin>>>,
    imported: HashMap<String, EvaluatorTypeOrigin>,
    declarations: HashMap<Span, String>,
}

pub(crate) enum MacroTypeBinding<'a> {
    External(usize, Span),
    Standard(&'static str),
    Alias(&'a str, &'a TypeAliasDeclaration),
}

#[derive(Debug)]
pub(crate) struct World {
    modules: Vec<ModuleInfo>,
}

impl World {
    fn quote_definition_module(&self, origin: &QuoteOrigin, caller: usize) -> Option<usize> {
        match &origin.module {
            QuoteModule::Local => Some(caller),
            QuoteModule::Linked(path) => self
                .modules
                .iter()
                .position(|module| module.path.as_ref() == Some(path)),
            QuoteModule::Unlinked(specifier) => self
                .modules
                .iter()
                .position(|module| module.path.is_none() && module.specifier == *specifier),
            QuoteModule::Prelude | QuoteModule::CompileTimeOnly => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum MacroNode {
    #[allow(dead_code)]
    SourceFile(Box<SourceFile>),
    Statement(Box<Statement>),
    Import(Box<ImportDeclaration>),
    Type(Box<TypeNode>),
    Expression(Box<Expression>),
    Pattern(Pattern),
    Identifier(Identifier),
    Annotation(Annotation),
    ClassMember(ClassMember),
    InterfaceMember(InterfaceMember),
    Parameter(Parameter),
}

/// A pending in-place mutation of a node-owned array.
///
/// Macro code can mutate a node array in place (`block.statements.push(..)`).
/// The array handed to the macro is a copy, so the mutation is recorded here
/// and written back onto the node once the macro finishes.
#[derive(Debug, Clone)]
pub(crate) struct ArrayMutation {
    /// Source rendering of the node that owns the mutated array.
    container: String,
    /// Name of the array property inside the owner.
    property: String,
    /// The mutated array.
    array: EvalArray<MacroValue>,
}

#[derive(Debug, Clone)]
pub(crate) struct MacroDiagnostic {
    message: Utf16String,
    code: Option<Utf16String>,
    severity: u8,
    node: Option<MacroNode>,
}

impl MacroNode {
    pub(crate) fn kind_name(&self) -> &'static str {
        match self {
            Self::SourceFile(_) => "SourceFile",
            Self::Statement(statement) => statement_kind_name(&statement.kind),
            Self::Import(_) => "ImportDeclaration",
            Self::Type(type_node) => type_kind_name(&type_node.kind),
            Self::Expression(expression) => expression_kind_name(&expression.kind),
            Self::Pattern(pattern) => pattern_kind_name(&pattern.kind),
            Self::Identifier(_) => "Identifier",
            Self::Annotation(_) => "Annotation",
            Self::ClassMember(member) => class_member_kind_name(&member.kind),
            Self::InterfaceMember(member) => interface_member_kind_name(&member.kind),
            Self::Parameter(_) => "Parameter",
        }
    }

    pub(crate) fn syntax_kind(&self) -> SyntaxKind {
        SyntaxKind::from_name(self.kind_name())
            .expect("macro node kind must belong to the canonical syntax catalog")
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub(crate) enum MacroValue {
    Undefined,
    Void,
    Null,
    Boolean(bool),
    Int(i64),
    Float(f64),
    String(String),
    UnpairedString(Utf16String),
    PreludeClass(&'static str),
    Array(EvalArray<MacroValue>),
    Node(MacroNode),
    Context,
    SourceFile(usize),
    TypeChecker(usize),
    Diagnostic(std::rc::Rc<std::cell::RefCell<MacroDiagnostic>>),
    SemanticObject(std::rc::Rc<SemanticTypeValue>),
    Promise(std::rc::Rc<Result<MacroValue, MacroValue>>),
    Opaque(String),
}

#[derive(Debug, Clone)]
pub(crate) struct SemanticTypeValue {
    kind: &'static str,
    display: String,
    data: std::rc::Rc<std::cell::RefCell<SemanticTypeData>>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SemanticTypeData {
    name: Option<String>,
    value: Option<MacroValue>,
    declaration: Option<MacroNode>,
    type_arguments: Vec<std::rc::Rc<SemanticTypeValue>>,
    members: Vec<SemanticMember>,
    base: Option<std::rc::Rc<SemanticTypeValue>>,
    interfaces: Vec<std::rc::Rc<SemanticTypeValue>>,
    is_async: bool,
    parameters: Vec<std::rc::Rc<SemanticTypeValue>>,
    return_type: Option<std::rc::Rc<SemanticTypeValue>>,
    is_tagged: bool,
    is_readonly: bool,
    elements: Vec<std::rc::Rc<SemanticTypeValue>>,
    constraint: Option<std::rc::Rc<SemanticTypeValue>>,
    is_static: bool,
    is_readonly_member: bool,
    is_optional: bool,
    is_method: bool,
    access: u8,
    canonical: Option<SemanticCanonical>,
    hierarchy: std::rc::Rc<HashMap<String, Vec<String>>>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SemanticCanonical {
    Never,
    Unknown,
    Void,
    Null,
    Undefined,
    Int,
    String,
    Boolean,
    Float,
    Symbol,
    Object,
    Literal(String),
    Named(String, Vec<SemanticCanonical>),
    Union(Vec<SemanticCanonical>),
    Intersection(Vec<SemanticCanonical>),
    Tuple(Vec<SemanticCanonical>),
    Function(Vec<SemanticCanonical>, Box<SemanticCanonical>),
    Other(String),
}

#[derive(Debug, Clone)]
pub(crate) struct SemanticMember {
    name: String,
    ty: std::rc::Rc<SemanticTypeValue>,
    is_static: bool,
    is_readonly: bool,
    is_optional: bool,
    is_method: bool,
    access: u8,
    declaration: Option<MacroNode>,
}

impl crate::evaluation::CastValue for MacroValue {
    fn array(&self) -> Option<&EvalArray<Self>> {
        self.as_array()
    }
    fn category(&self) -> &'static str {
        self.type_description()
    }
    fn matches_literal(&self, literal: &TypeLiteral) -> bool {
        match (self, literal) {
            (Self::Null, TypeLiteral::Null) | (Self::Undefined, TypeLiteral::Undefined) => true,
            (Self::Boolean(v), TypeLiteral::Boolean(w)) => v == w,
            (Self::Int(v), TypeLiteral::Int(w)) => {
                Some(*v) == crate::annotations::parse_int_literal(w)
            }
            (Self::Float(v), TypeLiteral::Float(w)) => {
                Some(*v) == crate::annotations::parse_float_literal(w)
            }
            (Self::String(v), TypeLiteral::String(w)) => v == &w.value,
            _ => false,
        }
    }
    fn matches_named(&self, name: &str) -> Option<bool> {
        if matches!(self, Self::Opaque(_)) {
            return None;
        }
        Some(match name {
            "Object" => matches!(
                self,
                Self::Array(_)
                    | Self::Node(_)
                    | Self::Context
                    | Self::SourceFile(_)
                    | Self::TypeChecker(_)
                    | Self::Diagnostic(_)
                    | Self::PreludeClass(_)
                    | Self::SemanticObject(_)
                    | Self::Promise(_)
            ),
            "Int" | "Float" | "String" | "Boolean" => self.type_description() == name,
            "Type" => matches!(self, Self::SemanticObject(_)),
            "Promise" => matches!(self, Self::Promise(_)),
            name if is_ast_type_name(name) => match self {
                Self::Node(node) => node_matches_type_name(node, name),
                Self::SemanticObject(value) => semantic_matches_type_name(value, name),
                _ => self.type_description() == name,
            },
            _ => return None,
        })
    }
}

impl MacroValue {
    pub(crate) fn as_array(&self) -> Option<&EvalArray<Self>> {
        match self {
            Self::Array(array) => Some(array),
            _ => None,
        }
    }

    fn from_utf16_string(value: Utf16String) -> Self {
        match value.to_utf8() {
            Ok(text) => Self::String(text),
            Err(_) => Self::UnpairedString(value),
        }
    }

    fn string_units(&self) -> Option<impl Iterator<Item = u16> + Clone + '_> {
        let (text, units): (&str, &[u16]) = match self {
            Self::String(text) => (text, &[]),
            Self::UnpairedString(value) => ("", value.units()),
            _ => return None,
        };
        Some(text.encode_utf16().chain(units.iter().copied()))
    }

    fn type_description(&self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Void => "void",
            Self::Null => "null",
            Self::Boolean(_) => "Boolean",
            Self::Int(_) => "Int",
            Self::Float(_) => "Float",
            Self::String(_) | Self::UnpairedString(_) => "String",
            Self::PreludeClass(_) => "Class",
            Self::Array(_) => "Array",
            Self::Node(node) => node.kind_name(),
            Self::Context => "MacroContext",
            Self::SourceFile(_) => "SourceFile",
            Self::TypeChecker(_) => "TypeChecker",
            Self::Diagnostic(_) => "Diagnostic",
            Self::SemanticObject(_) => "Type",
            Self::Promise(_) => "Promise",
            Self::Opaque(_) => "opaque compiler value",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct MacroError {
    span: Span,
    code: &'static str,
    message: String,
    flow: Option<Box<Flow>>,
}

impl MacroError {
    fn new(span: Span, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            span,
            code,
            message: message.into(),
            flow: None,
        }
    }

    fn diagnostic(self) -> Diagnostic {
        Diagnostic::error_with_code(self.span, self.code, self.message)
    }
}

pub(crate) type MacroResult<T> = Result<T, MacroError>;

#[derive(Debug)]
pub(crate) struct ExpansionState {
    array_writes: crate::evaluation::ArrayWrites<MacroValue>,
    diagnostics: Vec<Diagnostic>,
    steps: usize,
    next_hygiene_id: usize,
    quote_modules: BTreeSet<QuoteModule>,
    array_mutations: std::rc::Rc<std::cell::RefCell<Vec<ArrayMutation>>>,
    target: crate::CompilationTarget,
}

impl ExpansionState {
    pub(crate) fn new() -> Self {
        Self::new_with_target(crate::CompilationTarget::default())
    }

    pub(crate) fn new_with_target(target: crate::CompilationTarget) -> Self {
        Self {
            array_writes: crate::evaluation::ArrayWrites::new(MacroValue::as_array, || {
                MacroValue::Undefined
            }),
            diagnostics: Vec::new(),
            steps: 0,
            next_hygiene_id: 0,
            quote_modules: BTreeSet::new(),
            array_mutations: std::rc::Rc::new(std::cell::RefCell::new(Vec::new())),
            target,
        }
    }

    pub(crate) fn tick(&mut self, span: Span) -> MacroResult<()> {
        self.charge(span, 1)
    }

    fn charge(&mut self, span: Span, steps: usize) -> MacroResult<()> {
        self.steps += steps;
        if self.steps > MAX_EXECUTION_STEPS {
            return Err(MacroError::new(
                span,
                "macro-budget-exceeded",
                format!(
                    "macro expansion exceeded the execution budget of {MAX_EXECUTION_STEPS} steps"
                ),
            ));
        }
        Ok(())
    }

    pub(crate) fn push_error(&mut self, error: MacroError) {
        let diagnostic = error.diagnostic();
        if !self.diagnostics.contains(&diagnostic) {
            self.diagnostics.push(diagnostic);
        }
    }

    pub(crate) fn next_hygiene_id(&mut self) -> usize {
        let id = self.next_hygiene_id;
        self.next_hygiene_id += 1;
        id
    }

    pub(crate) fn take_diagnostics(&mut self) -> Vec<Diagnostic> {
        std::mem::take(&mut self.diagnostics)
    }
}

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

fn expand_loaded_source(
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

struct ModuleLoader<'a> {
    explicit_modules: &'a [MacroModule],
    modules: Vec<LoadedModule>,
    loaded_paths: HashMap<PathBuf, usize>,
    explicit_specifiers: HashMap<String, usize>,
    explicit_imports: HashMap<PathBuf, HashMap<String, usize>>,
    suppress_missing_root_edges: bool,
    diagnostics: Vec<Diagnostic>,
}

impl<'a> ModuleLoader<'a> {
    fn new(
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

    fn load_explicit_modules(&mut self) {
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

    fn load_explicit_module_source(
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

    fn discover(&mut self) {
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

    fn resolve_edge(&mut self, module_index: usize, edge: &StaticModuleEdge) -> Option<usize> {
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

    fn push_diagnostic(&mut self, diagnostic: Diagnostic) {
        if !self
            .diagnostics
            .iter()
            .any(|existing| existing == &diagnostic)
        {
            self.diagnostics.push(diagnostic);
        }
    }
}

fn build_world(loaded_modules: Vec<LoadedModule>) -> World {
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
    World { modules }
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

fn macro_required_modules(world: &World, reference: MacroReference) -> BTreeSet<usize> {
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

fn macro_dependency_cycles(world: &World) -> Vec<(usize, Diagnostic)> {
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
    fn new(module: LoadedModule, types: CastBindings) -> Self {
        let mut macros = Vec::new();
        let mut functions = Vec::new();
        collect_module_declarations(&module.source_file.statements, &mut macros, &mut functions);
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
            value_bindings,
            types,
            resolved_imports: module.resolved_imports,
            exports: HashMap::new(),
            imports: HashMap::new(),
        }
    }

    fn source_path(&self) -> String {
        self.path
            .as_deref()
            .map(display_path)
            .unwrap_or_else(|| self.specifier.clone())
    }
}

fn collect_module_exports(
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

fn compute_module_exports(modules: &[ModuleInfo]) -> Vec<HashMap<String, ImportBinding>> {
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

fn merge_star_binding(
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

fn prelude_binding(name: &str) -> Option<ImportBinding> {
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

fn standard_value_binding(source: &str, name: &str) -> ImportBinding {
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
        _ => None,
    }
    .unwrap_or(ImportBinding::Unknown)
}

fn standard_export_binding(source: &str, name: &str) -> Option<ImportBinding> {
    crate::stdlib::export_has_value(source, name)?.then(|| standard_value_binding(source, name))
}

fn resolve_export_binding(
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

fn resolve_namespace_binding(
    resolved_imports: &HashMap<String, usize>,
    source: &str,
) -> Option<ImportBinding> {
    match source {
        "std" => Some(ImportBinding::StdNamespace("std")),
        "std/ast" => Some(ImportBinding::StdNamespace("std/ast")),
        _ if crate::stdlib::module_exports(source).is_some() => Some(ImportBinding::Unknown),
        _ => resolved_imports
            .get(source)
            .copied()
            .map(ImportBinding::Namespace),
    }
}

fn resolve_local_import_binding(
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

fn collect_exports_from_statements(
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

fn local_declaration_binding(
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
    } else {
        module
            .value_bindings
            .contains(name)
            .then_some(ImportBinding::Unknown)
    }
}

fn collect_module_declarations(
    statements: &[Statement],
    macros: &mut Vec<MacroDeclaration>,
    functions: &mut Vec<FunctionDeclaration>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Macro(declaration) => macros.push(declaration.clone()),
            StatementKind::Function(declaration) => functions.push(declaration.clone()),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => {
                    collect_module_declarations(
                        std::slice::from_ref(declaration),
                        macros,
                        functions,
                    );
                }
                _ => {}
            },
            _ => {}
        }
    }
}

fn collect_imports(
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

impl MacroTypeBindings {
    pub(crate) fn from_statements(statements: &[Statement]) -> Self {
        let mut types = Self::default();
        types.collect(statements, "");
        types
    }

    pub(crate) fn for_imports(
        statements: &[Statement],
        reexports: HashMap<String, std::rc::Rc<HashMap<String, EvaluatorTypeOrigin>>>,
    ) -> Self {
        let mut types = Self {
            reexports,
            ..Self::default()
        };
        types.collect(statements, "");
        types
    }

    pub(crate) fn declared_name(&self, span: Span) -> Option<&str> {
        self.declarations.get(&span).map(String::as_str)
    }

    fn collect(&mut self, statements: &[Statement], prefix: &str) {
        for statement in statements {
            match &statement.kind {
                StatementKind::Import(import) => self.collect_import(import, prefix),
                StatementKind::Class(declaration) => {
                    self.collect_local(prefix, &declaration.name.name);
                }
                StatementKind::Interface(declaration) => {
                    self.collect_local(prefix, &declaration.name.name);
                }
                StatementKind::Enum(declaration) => {
                    self.collect_local(prefix, &declaration.name.name);
                }
                StatementKind::TypeAlias(alias) => {
                    let name = qualify_type_binding_name(prefix, &alias.name.name);
                    self.declarations.insert(alias.name.span, name.clone());
                    self.declarations.insert(statement.span, name.clone());
                    self.aliases.entry(name).or_insert_with(|| alias.clone());
                }
                StatementKind::Namespace(namespace) => {
                    let name = entity_name_path(&namespace.name);
                    if let Some(first) = namespace.name.segments.first() {
                        self.collect_local(prefix, &first.name);
                    }
                    self.collect(&namespace.body, &qualify_type_binding_name(prefix, &name));
                }
                StatementKind::Export(export) => match &export.kind {
                    ExportKind::Declaration(declaration)
                    | ExportKind::DefaultDeclaration(declaration) => {
                        self.collect(std::slice::from_ref(declaration), prefix);
                    }
                    _ => {}
                },
                StatementKind::DeclareGlobal(global) => self.collect(&global.body, prefix),
                _ => {}
            }
        }
    }

    fn collect_local(&mut self, prefix: &str, name: &str) {
        self.named
            .entry(qualify_type_binding_name(prefix, name))
            .or_insert(None);
    }

    fn collect_import(&mut self, import: &ImportDeclaration, prefix: &str) {
        let source = import.source.value.as_str();
        if let Some(namespace) = &import.namespace_import {
            let local = qualify_type_binding_name(prefix, &namespace.name);
            self.namespaces.insert(local.clone(), source.to_owned());
            self.named.insert(local, None);
        }
        if let Some(default) = &import.default_import {
            self.collect_local(prefix, &default.name);
            if let Some(origin) = self
                .reexports
                .get(source)
                .and_then(|exports| exports.get("default"))
            {
                self.imported
                    .insert(qualify_type_binding_name(prefix, &default.name), *origin);
            }
        }
        for specifier in &import.named_imports {
            let name = module_export_name(&specifier.imported);
            let canonical = self.imported_type(source, &name);
            if canonical.is_some() || crate::stdlib::export_has_type(source, &name) != Some(false) {
                let local = specifier.local.as_ref().map_or(&name, |local| &local.name);
                let local = qualify_type_binding_name(prefix, local);
                if let Some(origin) = self
                    .reexports
                    .get(source)
                    .and_then(|exports| exports.get(&name))
                {
                    self.imported.insert(local.clone(), *origin);
                }
                self.named.insert(local, canonical);
            }
        }
    }

    fn imported_type(&self, source: &str, name: &str) -> Option<&'static str> {
        standard_macro_type_name(source, name).or_else(|| {
            match self.reexports.get(source)?.get(name)? {
                EvaluatorTypeOrigin::Standard(name) => Some(*name),
                _ => None,
            }
        })
    }

    pub(crate) fn resolve(&self, type_node: &TypeNode) -> Option<&'static str> {
        self.resolve_inner(type_node, "", &mut HashSet::new())
    }

    fn resolve_inner(
        &self,
        type_node: &TypeNode,
        scope: &str,
        visiting: &mut HashSet<String>,
    ) -> Option<&'static str> {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => self.resolve_name(&name.name, scope, visiting),
            TypeNodeKind::Qualified { name, .. } => {
                self.resolve_name(&entity_name_path(name), scope, visiting)
            }
            TypeNodeKind::Parenthesized(inner) => self.resolve_inner(inner, scope, visiting),
            _ => None,
        }
    }

    fn resolve_name(
        &self,
        name: &str,
        scope: &str,
        visiting: &mut HashSet<String>,
    ) -> Option<&'static str> {
        match self.lookup(name, scope)? {
            MacroTypeBinding::Standard(name) => Some(name),
            MacroTypeBinding::Alias(qualified, alias) => alias
                .alias_type()
                .and_then(|type_node| self.resolve_alias(qualified, type_node, visiting)),
            _ => None,
        }
    }

    pub(crate) fn lookup(&self, name: &str, mut scope: &str) -> Option<MacroTypeBinding<'_>> {
        loop {
            let qualified = qualify_type_binding_name(scope, name);
            if let Some((qualified, alias)) = self.aliases.get_key_value(&qualified) {
                return Some(MacroTypeBinding::Alias(qualified, alias));
            }
            if let Some(origin) = self.imported.get(&qualified) {
                return Some((*origin).into());
            }
            if let Some((namespace, export)) = qualified.rsplit_once('.') {
                if let Some(source) = self.namespaces.get(namespace) {
                    if let Some(origin) = self
                        .reexports
                        .get(source)
                        .and_then(|exports| exports.get(export))
                    {
                        return Some((*origin).into());
                    }
                    return self
                        .imported_type(source, export)
                        .map(MacroTypeBinding::Standard);
                }
            }
            if let Some(canonical) = self.named.get(&qualified) {
                return canonical.map(MacroTypeBinding::Standard);
            }
            if scope.is_empty() {
                return canonical_prelude_type_name(name).map(MacroTypeBinding::Standard);
            }
            scope = scope.rsplit_once('.').map_or("", |(parent, _)| parent);
        }
    }

    fn resolve_alias(
        &self,
        name: &str,
        alias: &TypeNode,
        visiting: &mut HashSet<String>,
    ) -> Option<&'static str> {
        if !visiting.insert(name.to_owned()) {
            return None;
        }
        let scope = name.rsplit_once('.').map_or("", |(scope, _)| scope);
        let result = self.resolve_inner(alias, scope, visiting);
        visiting.remove(name);
        result
    }
}

impl From<EvaluatorTypeOrigin> for MacroTypeBinding<'_> {
    fn from(origin: EvaluatorTypeOrigin) -> Self {
        match origin {
            EvaluatorTypeOrigin::Standard(name) => Self::Standard(name),
            EvaluatorTypeOrigin::Declaration { module, span } => Self::External(module, span),
        }
    }
}

pub(crate) fn standard_macro_type_name(source: &str, name: &str) -> Option<&'static str> {
    match source {
        "std" => canonical_prelude_type_name(name).or_else(|| {
            matches!(name, "Optional" | "Nullable" | "Nullish")
                .then(|| crate::stdlib::export(source, name).map(|export| export.name))
                .flatten()
        }),
        "std/collections" if matches!(name, "Array" | "ReadonlyArray") => {
            crate::stdlib::export(source, name).map(|export| export.name)
        }
        "std/ast" => crate::stdlib::export(source, name)
            .filter(|export| is_ast_type_name(export.name))
            .map(|export| export.name),
        _ => None,
    }
}

fn canonical_prelude_type_name(name: &str) -> Option<&'static str> {
    if !crate::stdlib::PRELUDE_TYPES.contains(&name) {
        return None;
    }
    let module = crate::project::standard_declaration_module("std")?;
    let crate::project::LinkedType::Class { canonical, .. } =
        module.exports.get(name)?.ty.as_ref()?
    else {
        return None;
    };
    crate::project::std_prelude_class_name(canonical)
}

fn qualify_type_binding_name(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}.{name}")
    }
}

fn entity_name_path(name: &EntityName) -> String {
    name.segments
        .iter()
        .map(|segment| segment.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

pub(crate) fn static_type_module_edges(file: &SourceFile) -> Vec<String> {
    collect_static_module_edges(file)
        .into_iter()
        .map(|edge| edge.specifier)
        .collect()
}

fn collect_static_module_edges(source_file: &SourceFile) -> Vec<StaticModuleEdge> {
    let mut edges = Vec::new();
    collect_static_module_edges_from_statements(
        &source_file.statements,
        &mut edges,
        &mut HashSet::new(),
    );
    edges
}

fn collect_static_module_edges_from_statements(
    statements: &[Statement],
    edges: &mut Vec<StaticModuleEdge>,
    seen: &mut HashSet<String>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Import(import) => push_static_module_edge(&import.source, edges, seen),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Named {
                    source: Some(source),
                    ..
                }
                | ExportKind::All { source, .. } => push_static_module_edge(source, edges, seen),
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => {
                    collect_static_module_edges_from_statements(
                        std::slice::from_ref(declaration),
                        edges,
                        seen,
                    )
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                collect_static_module_edges_from_statements(&namespace.body, edges, seen)
            }
            StatementKind::DeclareGlobal(global) => {
                collect_static_module_edges_from_statements(&global.body, edges, seen)
            }
            _ => {}
        }
    }
}

fn push_static_module_edge(
    source: &StringLiteral,
    edges: &mut Vec<StaticModuleEdge>,
    seen: &mut HashSet<String>,
) {
    if seen.insert(source.value.clone()) {
        edges.push(StaticModuleEdge {
            specifier: source.value.clone(),
            span: source.span,
        });
    }
}

fn is_standard_library_specifier(specifier: &str) -> bool {
    specifier == "std" || specifier.starts_with("std/")
}

fn is_relative_specifier(specifier: &str) -> bool {
    specifier.starts_with("./")
        || specifier.starts_with("../")
        || Path::new(specifier).is_absolute()
}

fn resolve_relative_module_path(base_file: &Path, specifier: &str) -> Option<PathBuf> {
    crate::project::module_candidates(base_file, specifier)
        .into_iter()
        .find(|candidate| candidate.is_file())
        .map(|candidate| normalized_absolute_path(&candidate))
}

fn normalized_absolute_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push("..");
                }
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn display_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn declaration_name(statement: &Statement) -> Option<&str> {
    match &statement.kind {
        StatementKind::Function(declaration) => Some(&declaration.name.name),
        StatementKind::Class(declaration) => Some(&declaration.name.name),
        StatementKind::Interface(declaration) => Some(&declaration.name.name),
        StatementKind::Enum(declaration) => Some(&declaration.name.name),
        StatementKind::TypeAlias(declaration) => Some(&declaration.name.name),
        StatementKind::Namespace(declaration) => declaration
            .name
            .segments
            .last()
            .map(|name| name.name.as_str()),
        StatementKind::Annotation(declaration) => Some(&declaration.name.name),
        StatementKind::Macro(declaration) => Some(&declaration.name.name),
        _ => None,
    }
}

fn module_export_name(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::Identifier(identifier) => identifier.name.clone(),
        ModuleExportName::String(string) => string.value.clone(),
    }
}

fn resolve_macro<'a>(
    world: &'a World,
    module: usize,
    name: &str,
) -> Option<(MacroReference, &'a MacroDeclaration)> {
    let current = &world.modules[module];
    let reference = if let Some(index) = current.macro_names.get(name) {
        MacroReference {
            module,
            name: *index,
        }
    } else {
        match current.imports.get(name) {
            Some(ImportBinding::Macro(reference)) => *reference,
            _ => return None,
        }
    };
    let declaration = world
        .modules
        .get(reference.module)?
        .macros
        .get(reference.name)?;
    Some((reference, declaration))
}

fn resolve_annotation_macro<'a>(
    world: &'a World,
    module: usize,
    annotation: &Annotation,
) -> Option<(MacroReference, &'a MacroDeclaration)> {
    let mut module = module;
    if let Some(origin) = annotation.name.segments.first()?.quote_origin.as_deref() {
        module = world.quote_definition_module(origin, module)?;
    }
    match annotation.name.segments.as_slice() {
        [name] => resolve_macro(world, module, &name.name),
        [namespace, name] => {
            let ImportBinding::Namespace(target) =
                world.modules[module].imports.get(&namespace.name)?
            else {
                return None;
            };
            let ImportBinding::Macro(reference) = world.modules[*target].exports.get(&name.name)?
            else {
                return None;
            };
            let declaration = world
                .modules
                .get(reference.module)?
                .macros
                .get(reference.name)?;
            Some((*reference, declaration))
        }
        _ => None,
    }
}

fn expand_statement_list(
    world: &World,
    module: usize,
    statements: Vec<Statement>,
    depth: usize,
    state: &mut ExpansionState,
) -> Vec<Statement> {
    let mut expanded = Vec::new();
    for statement in statements {
        expanded.extend(expand_statement(world, module, statement, depth, state));
    }
    expanded
}

fn expand_statement(
    world: &World,
    module: usize,
    statement: Statement,
    depth: usize,
    state: &mut ExpansionState,
) -> Vec<Statement> {
    if depth > MAX_EXPANSION_DEPTH {
        state.push_error(MacroError::new(
            statement.span,
            "macro-recursion-limit",
            format!("macro expansion exceeded the depth limit of {MAX_EXPANSION_DEPTH}"),
        ));
        return vec![statement];
    }
    if let Err(error) = state.tick(statement.span) {
        state.push_error(error);
        return vec![statement];
    }

    if let StatementKind::Export(export) = statement.kind {
        let export_span = export.span;
        return match export.kind {
            ExportKind::Declaration(declaration) => {
                expand_statement(world, module, *declaration, depth, state)
                    .into_iter()
                    .map(|declaration| {
                        if matches!(declaration.kind, StatementKind::Export(_)) {
                            declaration
                        } else {
                            Statement {
                                span: export_span,
                                kind: StatementKind::Export(ExportDeclaration {
                                    span: export_span,
                                    kind: ExportKind::Declaration(Box::new(declaration)),
                                }),
                            }
                        }
                    })
                    .collect()
            }
            ExportKind::DefaultDeclaration(declaration) => {
                expand_statement(world, module, *declaration, depth, state)
                    .into_iter()
                    .map(|declaration| {
                        if matches!(declaration.kind, StatementKind::Export(_)) {
                            declaration
                        } else {
                            Statement {
                                span: export_span,
                                kind: StatementKind::Export(ExportDeclaration {
                                    span: export_span,
                                    kind: ExportKind::DefaultDeclaration(Box::new(declaration)),
                                }),
                            }
                        }
                    })
                    .collect()
            }
            ExportKind::DefaultExpression(mut expression) => {
                expand_expression_children(world, module, &mut expression, depth + 1, state);
                vec![Statement {
                    span: statement.span,
                    kind: StatementKind::Export(ExportDeclaration {
                        span: export_span,
                        kind: ExportKind::DefaultExpression(expression),
                    }),
                }]
            }
            other => vec![Statement {
                span: statement.span,
                kind: StatementKind::Export(ExportDeclaration {
                    span: export_span,
                    kind: other,
                }),
            }],
        };
    }

    let annotations = statement_annotations(&statement)
        .cloned()
        .unwrap_or_default();
    let mut macro_calls = Vec::new();
    for annotation in &annotations {
        if let Some((reference, declaration)) = resolve_annotation_macro(world, module, annotation)
        {
            macro_calls.push((annotation.clone(), reference, declaration.clone()));
        }
    }

    let mut current = vec![statement];
    let macro_count = macro_calls.len();
    for (macro_index, (annotation, reference, declaration)) in macro_calls.into_iter().enumerate() {
        let mut next = Vec::new();
        for candidate in current {
            let mut candidate = remove_annotation_from_statement(candidate, &annotation);
            match execute_statement_macro(
                world,
                module,
                &reference,
                &declaration,
                &annotation,
                &mut candidate,
                state,
            ) {
                Ok(MacroOutcome::Keep(updated)) => next.push(updated),
                Ok(MacroOutcome::Replace(statements)) => {
                    if statements.len() > 1 && macro_index + 1 < macro_count {
                        state.push_error(MacroError::new(
                            annotation.span,
                            "macro-expansion",
                            "a macro that expands to multiple statements cannot be followed by another macro on the same target",
                        ));
                    }
                    next.extend(statements);
                }
                Err(error) => {
                    state.push_error(error);
                    next.push(candidate);
                }
            }
        }
        current = next;
    }

    let mut expanded = Vec::new();
    for statement in current {
        let has_follow_up_macro = statement_annotations(&statement).is_some_and(|annotations| {
            annotations
                .iter()
                .any(|annotation| resolve_annotation_macro(world, module, annotation).is_some())
        });
        if has_follow_up_macro {
            expanded.extend(expand_statement(world, module, statement, depth + 1, state));
        } else {
            expanded.push(expand_statement_children(
                world, module, statement, depth, state,
            ));
        }
    }
    expanded
}

fn expand_statement_children(
    world: &World,
    module: usize,
    mut statement: Statement,
    depth: usize,
    state: &mut ExpansionState,
) -> Statement {
    match &mut statement.kind {
        StatementKind::Function(function) => {
            function.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut function.parameters),
                depth + 1,
                state,
            );
            expand_block_children(world, module, &mut function.body, depth + 1, state);
        }
        StatementKind::Variable(variable) => {
            expand_variable_children(world, module, variable, depth + 1, state);
        }
        StatementKind::Class(class) => {
            expand_class_heritage_children(world, module, &mut class.extends, depth + 1, state);
            expand_class_members(world, module, &mut class.members, depth + 1, state);
        }
        StatementKind::Enum(enumeration) => {
            for member in &mut enumeration.members {
                if let Some(initializer) = &mut member.initializer {
                    expand_expression_children(world, module, initializer, depth + 1, state);
                }
            }
        }
        StatementKind::Interface(interface) => {
            expand_interface_members(world, module, &mut interface.members, depth + 1, state);
        }
        StatementKind::Namespace(namespace) => {
            namespace.body = expand_statement_list(
                world,
                module,
                std::mem::take(&mut namespace.body),
                depth + 1,
                state,
            );
        }
        StatementKind::DeclareGlobal(global) => {
            global.body = expand_statement_list(
                world,
                module,
                std::mem::take(&mut global.body),
                depth + 1,
                state,
            );
        }
        StatementKind::Block(block) => {
            expand_block_children(world, module, block, depth + 1, state);
        }
        StatementKind::If(branch) => {
            expand_expression_children(world, module, &mut branch.condition, depth + 1, state);
            *branch.then_branch = expand_statement_children(
                world,
                module,
                (*branch.then_branch).clone(),
                depth + 1,
                state,
            );
            if let Some(else_branch) = &mut branch.else_branch {
                **else_branch = expand_statement_children(
                    world,
                    module,
                    (**else_branch).clone(),
                    depth + 1,
                    state,
                );
            }
        }
        StatementKind::While(loop_statement) => {
            expand_expression_children(
                world,
                module,
                &mut loop_statement.condition,
                depth + 1,
                state,
            );
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
        }
        StatementKind::DoWhile(loop_statement) => {
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
            expand_expression_children(
                world,
                module,
                &mut loop_statement.condition,
                depth + 1,
                state,
            );
        }
        StatementKind::For(loop_statement) => {
            if let Some(initializer) = &mut loop_statement.initializer {
                match initializer {
                    ForInitializer::Variable(variable) => {
                        expand_variable_children(world, module, variable, depth + 1, state);
                    }
                    ForInitializer::Expression(expression) => {
                        expand_expression_children(world, module, expression, depth + 1, state);
                    }
                }
            }
            if let Some(condition) = &mut loop_statement.condition {
                expand_expression_children(world, module, condition, depth + 1, state);
            }
            if let Some(update) = &mut loop_statement.update {
                expand_expression_children(world, module, update, depth + 1, state);
            }
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
        }
        StatementKind::ForIn(loop_statement) => {
            expand_each_binding_children(
                world,
                module,
                &mut loop_statement.binding,
                depth + 1,
                state,
            );
            expand_expression_children(
                world,
                module,
                &mut loop_statement.expression,
                depth + 1,
                state,
            );
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
        }
        StatementKind::ForOf(loop_statement) => {
            expand_each_binding_children(
                world,
                module,
                &mut loop_statement.binding,
                depth + 1,
                state,
            );
            expand_expression_children(
                world,
                module,
                &mut loop_statement.expression,
                depth + 1,
                state,
            );
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
        }
        StatementKind::Try(try_statement) => {
            expand_block_children(world, module, &mut try_statement.body, depth + 1, state);
            for clause in &mut try_statement.catch_clauses {
                if let Some(parameter) = &mut clause.parameter {
                    if let Some(guard) = &mut parameter.guard {
                        expand_expression_children(world, module, guard, depth + 1, state);
                    }
                }
                expand_block_children(world, module, &mut clause.body, depth + 1, state);
            }
            if let Some(finally_body) = &mut try_statement.finally_body {
                expand_block_children(world, module, finally_body, depth + 1, state);
            }
        }
        StatementKind::Return(return_statement) => {
            if let Some(argument) = &mut return_statement.argument {
                expand_expression_children(world, module, argument, depth + 1, state);
            }
        }
        StatementKind::Expression(expression) => {
            expand_expression_children(world, module, &mut expression.expression, depth + 1, state);
        }
        StatementKind::Using(using_statement) => {
            for declaration in &mut using_statement.declarations {
                expand_expression_children(
                    world,
                    module,
                    &mut declaration.initializer,
                    depth + 1,
                    state,
                );
            }
        }
        _ => {}
    }
    statement
}

fn expand_each_binding_children(
    world: &World,
    module: usize,
    binding: &mut ForEachBinding,
    depth: usize,
    state: &mut ExpansionState,
) {
    match binding {
        ForEachBinding::Variable(variable) => {
            expand_variable_children(world, module, variable, depth, state);
        }
        ForEachBinding::Expression(expression) => {
            expand_expression_children(world, module, expression, depth, state);
        }
    }
}

fn expand_variable_children(
    world: &World,
    module: usize,
    variable: &mut VariableStatement,
    depth: usize,
    state: &mut ExpansionState,
) {
    for declaration in &mut variable.declarations {
        expand_binding_pattern_children(world, module, &mut declaration.pattern, depth, state);
        if let Some(initializer) = &mut declaration.initializer {
            expand_expression_children(world, module, initializer, depth, state);
        }
    }
}

fn expand_binding_pattern_children(
    world: &World,
    module: usize,
    pattern: &mut BindingPattern,
    depth: usize,
    state: &mut ExpansionState,
) {
    let BindingPattern::Array(array) = pattern else {
        return;
    };
    for element in &mut array.elements {
        match element {
            ArrayBindingElement::Binding {
                pattern,
                default_value,
                ..
            } => {
                expand_binding_pattern_children(world, module, pattern, depth, state);
                if let Some(default_value) = default_value {
                    expand_expression_children(world, module, default_value, depth, state);
                }
            }
            ArrayBindingElement::Rest(rest) => {
                expand_binding_pattern_children(world, module, &mut rest.pattern, depth, state);
            }
            ArrayBindingElement::Hole(_) => {}
        }
    }
}

fn expand_class_heritage_children(
    world: &World,
    module: usize,
    heritage: &mut Option<ClassHeritage>,
    depth: usize,
    state: &mut ExpansionState,
) {
    if let Some(ClassHeritage::Expression(expression)) = heritage {
        expand_expression_children(world, module, expression, depth, state);
    }
}

fn expand_expression_children(
    world: &World,
    module: usize,
    expression: &mut Expression,
    depth: usize,
    state: &mut ExpansionState,
) {
    match &mut expression.kind {
        ExpressionKind::ArrayLiteral(elements) => {
            for element in elements {
                match element {
                    ArrayElement::Expression(expression) => {
                        expand_expression_children(world, module, expression, depth, state)
                    }
                    ArrayElement::Spread(spread) => expand_expression_children(
                        world,
                        module,
                        &mut spread.argument,
                        depth,
                        state,
                    ),
                    ArrayElement::Hole => {}
                }
            }
        }
        ExpressionKind::Parenthesized(inner)
        | ExpressionKind::Unary { operand: inner, .. }
        | ExpressionKind::Update { operand: inner, .. }
        | ExpressionKind::Await(inner) => {
            expand_expression_children(world, module, inner, depth, state);
        }
        ExpressionKind::Binary { left, right, .. } => {
            expand_expression_children(world, module, left, depth, state);
            expand_expression_children(world, module, right, depth, state);
        }
        ExpressionKind::InstanceOf { value, .. } => {
            expand_expression_children(world, module, value, depth, state);
        }
        ExpressionKind::Conditional {
            condition,
            when_true,
            when_false,
        } => {
            expand_expression_children(world, module, condition, depth, state);
            expand_expression_children(world, module, when_true, depth, state);
            expand_expression_children(world, module, when_false, depth, state);
        }
        ExpressionKind::Assignment { target, value, .. } => {
            expand_expression_children(world, module, target, depth, state);
            expand_expression_children(world, module, value, depth, state);
        }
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
        } => {
            expand_expression_children(world, module, callee, depth, state);
            for argument in arguments {
                match argument {
                    CallArgument::Expression(expression) => {
                        expand_expression_children(world, module, expression, depth, state)
                    }
                    CallArgument::Spread(spread) => expand_expression_children(
                        world,
                        module,
                        &mut spread.argument,
                        depth,
                        state,
                    ),
                }
            }
            if let Some(closure) = trailing_closure {
                expand_arrow_function_children(world, module, closure, depth, state);
            }
        }
        ExpressionKind::Member { object, .. } => {
            expand_expression_children(world, module, object, depth, state);
        }
        ExpressionKind::Index { object, index, .. } => {
            expand_expression_children(world, module, object, depth, state);
            expand_expression_children(world, module, index, depth, state);
        }
        ExpressionKind::Yield(yield_expression) => {
            if let Some(argument) = &mut yield_expression.argument {
                expand_expression_children(world, module, argument, depth, state);
            }
        }
        ExpressionKind::Arrow(arrow) => {
            expand_arrow_function_children(world, module, arrow, depth, state);
        }
        ExpressionKind::Function(function) => {
            function.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut function.parameters),
                depth + 1,
                state,
            );
            expand_block_children(world, module, &mut function.body, depth + 1, state);
        }
        ExpressionKind::Class(class) => {
            expand_class_heritage_children(world, module, &mut class.extends, depth + 1, state);
            expand_class_members(world, module, &mut class.members, depth + 1, state);
        }
        ExpressionKind::Import(import) => {
            expand_expression_children(world, module, &mut import.argument, depth, state);
        }
        ExpressionKind::As { expression, .. } => {
            expand_expression_children(world, module, expression, depth, state);
        }
        ExpressionKind::Match(match_expression) => {
            expand_expression_children(world, module, &mut match_expression.subject, depth, state);
            for arm in &mut match_expression.arms {
                if let Some(guard) = &mut arm.guard {
                    expand_expression_children(world, module, guard, depth, state);
                }
                match &mut arm.body {
                    MatchArmBody::Expression(expression) => {
                        expand_expression_children(world, module, expression, depth, state)
                    }
                    MatchArmBody::Block(block) => {
                        expand_block_children(world, module, block, depth + 1, state)
                    }
                }
            }
        }
        ExpressionKind::Template(template) => {
            for expression in &mut template.expressions {
                expand_expression_children(world, module, expression, depth, state);
            }
        }
        ExpressionKind::Quote(_) => {}
        ExpressionKind::Identifier(_)
        | ExpressionKind::IntLiteral(_)
        | ExpressionKind::FloatLiteral(_)
        | ExpressionKind::StringLiteral(_)
        | ExpressionKind::BooleanLiteral(_)
        | ExpressionKind::NullLiteral
        | ExpressionKind::UndefinedLiteral
        | ExpressionKind::This
        | ExpressionKind::Super
        | ExpressionKind::Annotation(_) => {}
    }
}

fn expand_arrow_function_children(
    world: &World,
    module: usize,
    arrow: &mut ArrowFunctionExpression,
    depth: usize,
    state: &mut ExpansionState,
) {
    arrow.parameters = expand_parameters(
        world,
        module,
        std::mem::take(&mut arrow.parameters),
        depth + 1,
        state,
    );
    match &mut arrow.body {
        ArrowFunctionBody::Block(block) => {
            expand_block_children(world, module, block, depth + 1, state);
        }
        ArrowFunctionBody::Expression(expression) => {
            expand_expression_children(world, module, expression, depth + 1, state);
        }
    }
}

fn expand_block_children(
    world: &World,
    module: usize,
    block: &mut BlockStatement,
    depth: usize,
    state: &mut ExpansionState,
) {
    block.statements = expand_statement_list(
        world,
        module,
        std::mem::take(&mut block.statements),
        depth,
        state,
    );
}

fn expand_class_members(
    world: &World,
    module: usize,
    members: &mut Vec<ClassMember>,
    depth: usize,
    state: &mut ExpansionState,
) {
    let mut expanded = Vec::new();
    for member in std::mem::take(members) {
        let annotations = member.annotations.clone();
        let macro_calls = annotations
            .iter()
            .filter_map(|annotation| {
                let (reference, declaration) = resolve_annotation_macro(world, module, annotation)?;
                Some((annotation.clone(), reference, declaration.clone()))
            })
            .collect::<Vec<_>>();

        if macro_calls.is_empty() {
            expanded.push(expand_class_member_children(
                world, module, member, depth, state,
            ));
            continue;
        }

        let mut current = vec![member];
        let macro_count = macro_calls.len();
        for (macro_index, (annotation, reference, declaration)) in
            macro_calls.into_iter().enumerate()
        {
            let mut next = Vec::new();
            for mut candidate in current {
                candidate.annotations.retain(|item| item != &annotation);
                match execute_class_member_macro(
                    world,
                    module,
                    &reference,
                    &declaration,
                    &annotation,
                    &mut candidate,
                    state,
                ) {
                    Ok(MacroOutcome::Keep(updated)) => next.push(updated),
                    Ok(MacroOutcome::Replace(mut values)) => {
                        if values.len() > 1 && macro_index + 1 < macro_count {
                            state.push_error(MacroError::new(
                                annotation.span,
                                "macro-expansion",
                                "a macro that expands to multiple class members cannot be followed by another macro on the same target",
                            ));
                        }
                        next.append(&mut values);
                    }
                    Err(error) => {
                        state.push_error(error);
                        next.push(candidate);
                    }
                }
            }
            current = next;
        }
        for member in current {
            expanded.push(expand_class_member_children(
                world, module, member, depth, state,
            ));
        }
    }
    *members = expanded;
}

fn expand_class_member_children(
    world: &World,
    module: usize,
    mut member: ClassMember,
    depth: usize,
    state: &mut ExpansionState,
) -> ClassMember {
    match &mut member.kind {
        ClassMemberKind::Field(field) => {
            if let MemberName::Computed(expression) = &mut field.name {
                expand_expression_children(world, module, expression, depth + 1, state);
            }
            if let Some(initializer) = &mut field.initializer {
                expand_expression_children(world, module, initializer, depth + 1, state);
            }
        }
        ClassMemberKind::Method(method) => {
            if let MemberName::Computed(expression) = &mut method.name {
                expand_expression_children(world, module, expression, depth + 1, state);
            }
            method.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut method.parameters),
                depth + 1,
                state,
            );
            expand_block_children(world, module, &mut method.body, depth + 1, state);
        }
        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
            if let MemberName::Computed(expression) = &mut accessor.name {
                expand_expression_children(world, module, expression, depth + 1, state);
            }
            accessor.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut accessor.parameters),
                depth + 1,
                state,
            );
            if let Some(body) = &mut accessor.body {
                expand_block_children(world, module, body, depth + 1, state);
            }
        }
        ClassMemberKind::Constructor(constructor) => {
            constructor.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut constructor.parameters),
                depth + 1,
                state,
            );
            expand_block_children(world, module, &mut constructor.body, depth + 1, state);
        }
        ClassMemberKind::StaticBlock(block) => {
            expand_block_children(world, module, &mut block.body, depth + 1, state);
        }
        _ => {}
    }
    member
}

fn expand_interface_members(
    world: &World,
    module: usize,
    members: &mut Vec<InterfaceMember>,
    depth: usize,
    state: &mut ExpansionState,
) {
    let mut expanded = Vec::new();
    for member in std::mem::take(members) {
        let macro_calls = member
            .annotations
            .iter()
            .filter_map(|annotation| {
                let (reference, declaration) = resolve_annotation_macro(world, module, annotation)?;
                Some((annotation.clone(), reference, declaration.clone()))
            })
            .collect::<Vec<_>>();

        if macro_calls.is_empty() {
            expanded.push(expand_interface_member_children(
                world, module, member, depth, state,
            ));
            continue;
        }

        let mut current = vec![member];
        let macro_count = macro_calls.len();
        for (macro_index, (annotation, reference, declaration)) in
            macro_calls.into_iter().enumerate()
        {
            let mut next = Vec::new();
            for mut candidate in current {
                candidate.annotations.retain(|item| item != &annotation);
                match execute_interface_member_macro(
                    world,
                    module,
                    &reference,
                    &declaration,
                    &annotation,
                    &mut candidate,
                    state,
                ) {
                    Ok(MacroOutcome::Keep(updated)) => next.push(updated),
                    Ok(MacroOutcome::Replace(mut values)) => {
                        if values.len() > 1 && macro_index + 1 < macro_count {
                            state.push_error(MacroError::new(
                                annotation.span,
                                "macro-expansion",
                                "a macro that expands to multiple interface members cannot be followed by another macro on the same target",
                            ));
                        }
                        next.append(&mut values);
                    }
                    Err(error) => {
                        state.push_error(error);
                        next.push(candidate);
                    }
                }
            }
            current = next;
        }
        for member in current {
            expanded.push(expand_interface_member_children(
                world, module, member, depth, state,
            ));
        }
    }
    *members = expanded;
}

fn expand_interface_member_children(
    world: &World,
    module: usize,
    mut member: InterfaceMember,
    depth: usize,
    state: &mut ExpansionState,
) -> InterfaceMember {
    match &mut member.kind {
        InterfaceMemberKind::Field(field) => {
            if let MemberName::Computed(expression) = &mut field.name {
                expand_expression_children(world, module, expression, depth + 1, state);
            }
        }
        InterfaceMemberKind::Method(method)
        | InterfaceMemberKind::Getter(method)
        | InterfaceMemberKind::Setter(method) => {
            if let MemberName::Computed(expression) = &mut method.name {
                expand_expression_children(world, module, expression, depth + 1, state);
            }
            method.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut method.parameters),
                depth + 1,
                state,
            );
            if let Some(body) = &mut method.body {
                expand_block_children(world, module, body, depth + 1, state);
            }
        }
        InterfaceMemberKind::CallSignature(signature)
        | InterfaceMemberKind::ConstructSignature(signature) => {
            signature.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut signature.parameters),
                depth + 1,
                state,
            );
        }
        _ => {}
    }
    member
}

fn expand_parameters(
    world: &World,
    module: usize,
    parameters: Vec<Parameter>,
    depth: usize,
    state: &mut ExpansionState,
) -> Vec<Parameter> {
    let mut expanded = Vec::new();
    for parameter in parameters {
        let macro_calls = parameter
            .annotations
            .iter()
            .filter_map(|annotation| {
                let (reference, declaration) = resolve_annotation_macro(world, module, annotation)?;
                Some((annotation.clone(), reference, declaration.clone()))
            })
            .collect::<Vec<_>>();

        if macro_calls.is_empty() {
            let mut parameter = parameter;
            expand_parameter_children(world, module, &mut parameter, depth, state);
            expanded.push(parameter);
            continue;
        }

        let mut current = vec![parameter];
        let macro_count = macro_calls.len();
        for (macro_index, (annotation, reference, declaration)) in
            macro_calls.into_iter().enumerate()
        {
            let mut next = Vec::new();
            for mut candidate in current {
                candidate.annotations.retain(|item| item != &annotation);
                match execute_parameter_macro(
                    world,
                    module,
                    &reference,
                    &declaration,
                    &annotation,
                    &mut candidate,
                    state,
                ) {
                    Ok(MacroOutcome::Keep(updated)) => next.push(updated),
                    Ok(MacroOutcome::Replace(mut values)) => {
                        if values.len() > 1 && macro_index + 1 < macro_count {
                            state.push_error(MacroError::new(
                                annotation.span,
                                "macro-expansion",
                                "a macro that expands to multiple parameters cannot be followed by another macro on the same target",
                            ));
                        }
                        next.append(&mut values);
                    }
                    Err(error) => {
                        state.push_error(error);
                        next.push(candidate);
                    }
                }
            }
            current = next;
        }
        for mut parameter in current {
            expand_parameter_children(world, module, &mut parameter, depth, state);
            expanded.push(parameter);
        }
    }
    expanded
}

fn expand_parameter_children(
    world: &World,
    module: usize,
    parameter: &mut Parameter,
    depth: usize,
    state: &mut ExpansionState,
) {
    expand_binding_pattern_children(world, module, &mut parameter.pattern, depth, state);
    if let Some(default_value) = &mut parameter.default_value {
        expand_expression_children(world, module, default_value, depth, state);
    }
}

enum MacroOutcome<T> {
    Keep(T),
    Replace(Vec<T>),
}

fn retained_statement(fallback: &Statement, retained: Option<MacroNode>) -> Statement {
    match retained {
        Some(MacroNode::Statement(statement)) => *statement,
        _ => fallback.clone(),
    }
}

fn execute_statement_macro(
    world: &World,
    module: usize,
    reference: &MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: &mut Statement,
    state: &mut ExpansionState,
) -> MacroResult<MacroOutcome<Statement>> {
    let (value, retained) = execute_macro(
        world,
        module,
        *reference,
        declaration,
        annotation,
        MacroNode::Statement(Box::new(target.clone())),
        state,
    )?;
    validate_macro_return(world, reference.module, declaration, &value)?;
    if matches!(value, MacroValue::Void | MacroValue::Undefined) {
        return Ok(MacroOutcome::Keep(retained_statement(target, retained)));
    }
    macro_value_to_statements(value, annotation.span).map(MacroOutcome::Replace)
}

fn execute_class_member_macro(
    world: &World,
    module: usize,
    reference: &MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: &mut ClassMember,
    state: &mut ExpansionState,
) -> MacroResult<MacroOutcome<ClassMember>> {
    let (value, retained) = execute_macro(
        world,
        module,
        *reference,
        declaration,
        annotation,
        MacroNode::ClassMember(target.clone()),
        state,
    )?;
    validate_macro_return(world, reference.module, declaration, &value)?;
    if matches!(value, MacroValue::Void | MacroValue::Undefined) {
        let retained = match retained {
            Some(MacroNode::ClassMember(member)) => member,
            _ => target.clone(),
        };
        return Ok(MacroOutcome::Keep(retained));
    }
    macro_value_to_class_members(value, annotation.span).map(MacroOutcome::Replace)
}

fn execute_interface_member_macro(
    world: &World,
    module: usize,
    reference: &MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: &mut InterfaceMember,
    state: &mut ExpansionState,
) -> MacroResult<MacroOutcome<InterfaceMember>> {
    let (value, retained) = execute_macro(
        world,
        module,
        *reference,
        declaration,
        annotation,
        MacroNode::InterfaceMember(target.clone()),
        state,
    )?;
    validate_macro_return(world, reference.module, declaration, &value)?;
    if matches!(value, MacroValue::Void | MacroValue::Undefined) {
        let retained = match retained {
            Some(MacroNode::InterfaceMember(member)) => member,
            _ => target.clone(),
        };
        return Ok(MacroOutcome::Keep(retained));
    }
    macro_value_to_interface_members(value, annotation.span).map(MacroOutcome::Replace)
}

fn execute_parameter_macro(
    world: &World,
    module: usize,
    reference: &MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: &mut Parameter,
    state: &mut ExpansionState,
) -> MacroResult<MacroOutcome<Parameter>> {
    let (value, retained) = execute_macro(
        world,
        module,
        *reference,
        declaration,
        annotation,
        MacroNode::Parameter(target.clone()),
        state,
    )?;
    validate_macro_return(world, reference.module, declaration, &value)?;
    if matches!(value, MacroValue::Void | MacroValue::Undefined) {
        let retained = match retained {
            Some(MacroNode::Parameter(parameter)) => parameter,
            _ => target.clone(),
        };
        return Ok(MacroOutcome::Keep(retained));
    }
    macro_value_to_parameters(value, annotation.span).map(MacroOutcome::Replace)
}

fn statement_annotations(statement: &Statement) -> Option<&Vec<Annotation>> {
    match &statement.kind {
        StatementKind::Import(declaration) => Some(&declaration.annotations),
        StatementKind::Function(declaration) => Some(&declaration.annotations),
        StatementKind::Class(declaration) => Some(&declaration.annotations),
        StatementKind::Enum(declaration) => Some(&declaration.annotations),
        StatementKind::Interface(declaration) => Some(&declaration.annotations),
        StatementKind::TypeAlias(declaration) => Some(&declaration.annotations),
        StatementKind::Namespace(declaration) => Some(&declaration.annotations),
        StatementKind::Annotation(declaration) => Some(&declaration.annotations),
        StatementKind::Macro(declaration) => Some(&declaration.annotations),
        _ => None,
    }
}

fn remove_annotation_from_statement(
    mut statement: Statement,
    annotation: &Annotation,
) -> Statement {
    if let Some(annotations) = statement_annotations_mut(&mut statement) {
        annotations.retain(|item| item != annotation);
    }
    statement
}

fn statement_annotations_mut(statement: &mut Statement) -> Option<&mut Vec<Annotation>> {
    match &mut statement.kind {
        StatementKind::Import(declaration) => Some(&mut declaration.annotations),
        StatementKind::Function(declaration) => Some(&mut declaration.annotations),
        StatementKind::Class(declaration) => Some(&mut declaration.annotations),
        StatementKind::Enum(declaration) => Some(&mut declaration.annotations),
        StatementKind::Interface(declaration) => Some(&mut declaration.annotations),
        StatementKind::TypeAlias(declaration) => Some(&mut declaration.annotations),
        StatementKind::Namespace(declaration) => Some(&mut declaration.annotations),
        StatementKind::Annotation(declaration) => Some(&mut declaration.annotations),
        StatementKind::Macro(declaration) => Some(&mut declaration.annotations),
        _ => None,
    }
}

fn statement_kind_name(kind: &StatementKind) -> &'static str {
    match kind {
        StatementKind::Import(_) => "ImportDeclaration",
        StatementKind::Export(export) => match export.kind {
            ExportKind::DefaultDeclaration(_) | ExportKind::DefaultExpression(_) => {
                "ExportDefaultDeclaration"
            }
            _ => "ExportDeclaration",
        },
        StatementKind::Function(_) => "FunctionDeclaration",
        StatementKind::Class(_) => "ClassDeclaration",
        StatementKind::Enum(_) => "EnumDeclaration",
        StatementKind::Interface(_) => "InterfaceDeclaration",
        StatementKind::TypeAlias(declaration) => {
            if declaration.is_computation() {
                "TypeDeclaration"
            } else {
                "TypeStatement"
            }
        }
        StatementKind::Namespace(_) => "NamespaceDeclaration",
        StatementKind::Annotation(_) => "AnnotationDeclaration",
        StatementKind::Macro(_) => "MacroDeclaration",
        StatementKind::DeclareGlobal(_) => "DeclareGlobalDeclaration",
        StatementKind::Variable(_) => "VariableStatement",
        StatementKind::Return(_) => "ReturnStatement",
        StatementKind::If(_) => "IfStatement",
        StatementKind::While(_) => "WhileStatement",
        StatementKind::DoWhile(_) => "DoWhileStatement",
        StatementKind::For(_) => "ForStatement",
        StatementKind::ForIn(_) => "ForInStatement",
        StatementKind::ForOf(_) => "ForOfStatement",
        StatementKind::Break(_) => "BreakStatement",
        StatementKind::Continue(_) => "ContinueStatement",
        StatementKind::Try(_) => "TryStatement",
        StatementKind::Using(_) => "VariableStatement",
        StatementKind::Block(_) => "BlockStatement",
        StatementKind::Expression(_) => "ExpressionStatement",
        StatementKind::Empty => "Statement",
    }
}

pub(crate) fn class_member_kind_name(kind: &ClassMemberKind) -> &'static str {
    match kind {
        ClassMemberKind::Field(_) => "ClassFieldDeclaration",
        ClassMemberKind::Method(_) => "ClassMethodDeclaration",
        ClassMemberKind::Getter(_) => "ClassGetterDeclaration",
        ClassMemberKind::Setter(_) => "ClassSetterDeclaration",
        ClassMemberKind::Constructor(_) => "ClassConstructorDeclaration",
        ClassMemberKind::IndexSignature(_) => "ClassMember",
        ClassMemberKind::StaticBlock(_) => "StaticBlockDeclaration",
    }
}

pub(crate) fn interface_member_kind_name(kind: &InterfaceMemberKind) -> &'static str {
    match kind {
        InterfaceMemberKind::Field(_) => "InterfaceFieldDeclaration",
        InterfaceMemberKind::Method(_) => "InterfaceMethodDeclaration",
        InterfaceMemberKind::Getter(_) => "InterfaceGetterDeclaration",
        InterfaceMemberKind::Setter(_) => "InterfaceSetterDeclaration",
        InterfaceMemberKind::IndexSignature(_) => "InterfaceMember",
        InterfaceMemberKind::CallSignature(_) => "InterfaceCallSignature",
        InterfaceMemberKind::ConstructSignature(_) => "InterfaceConstructSignature",
    }
}

fn expression_kind_name(kind: &ExpressionKind) -> &'static str {
    match kind {
        ExpressionKind::Identifier(_) => "Identifier",
        ExpressionKind::IntLiteral(_) => "IntLiteral",
        ExpressionKind::FloatLiteral(_) => "FloatLiteral",
        ExpressionKind::StringLiteral(_) => "StringLiteral",
        ExpressionKind::BooleanLiteral(_) => "BooleanLiteral",
        ExpressionKind::NullLiteral => "NullLiteral",
        ExpressionKind::UndefinedLiteral => "UndefinedLiteral",
        ExpressionKind::This => "ThisExpression",
        ExpressionKind::Super => "SuperExpression",
        ExpressionKind::ArrayLiteral(_) => "ArrayLiteral",
        ExpressionKind::Parenthesized(_) => "ParenthesizedExpression",
        ExpressionKind::Unary { .. } => "UnaryExpression",
        ExpressionKind::Update { .. } => "UpdateExpression",
        ExpressionKind::Binary { .. } => "BinaryExpression",
        ExpressionKind::InstanceOf { .. } => "InstanceOfExpression",
        ExpressionKind::Conditional { .. } => "ConditionalExpression",
        ExpressionKind::Assignment { .. } => "AssignmentExpression",
        ExpressionKind::Call { .. } => "CallExpression",
        ExpressionKind::Member { .. } => "MemberExpression",
        ExpressionKind::Index { .. } => "IndexExpression",
        ExpressionKind::New { .. } => "CallExpression",
        ExpressionKind::Await(_) => "AwaitExpression",
        ExpressionKind::Yield(_) => "YieldExpression",
        ExpressionKind::Arrow(_) => "ArrowFunctionExpression",
        ExpressionKind::Function(_) => "GeneratorFunctionExpression",
        ExpressionKind::Class(_) => "Expression",
        ExpressionKind::Import(_) => "ImportExpression",
        ExpressionKind::As { .. } => "AsExpression",
        ExpressionKind::Match(_) => "MatchExpression",
        ExpressionKind::Quote(_) => "QuoteExpression",
        ExpressionKind::Template(_) => "TemplateLiteral",
        ExpressionKind::Annotation(_) => "Annotation",
    }
}

fn pattern_kind_name(kind: &PatternKind) -> &'static str {
    match kind {
        PatternKind::Wildcard => "WildcardPattern",
        PatternKind::Hole => "WildcardPattern",
        PatternKind::Binding(_) => "IdentifierPattern",
        PatternKind::Literal(_) => "LiteralPattern",
        PatternKind::FloatConstant(_) => "FloatConstantPattern",
        PatternKind::Type { .. } => "TypePattern",
        PatternKind::Or(_) => "OrPattern",
        PatternKind::Array(_) => "ArrayPattern",
        PatternKind::Enum { .. } => "EnumPattern",
        PatternKind::Rest(_) => "Pattern",
    }
}

fn type_kind_name(kind: &TypeNodeKind) -> &'static str {
    match kind {
        TypeNodeKind::Named { name, .. } => {
            if matches!(name.name.as_str(), "unknown" | "never" | "void" | "this") {
                "KeywordType"
            } else {
                "TypeReference"
            }
        }
        TypeNodeKind::Qualified { .. } => "TypeReference",
        TypeNodeKind::Array(_) => "ArrayType",
        TypeNodeKind::Tuple(_) => "TupleType",
        TypeNodeKind::Union(_) => "UnionType",
        TypeNodeKind::Intersection(_) => "IntersectionType",
        TypeNodeKind::Literal(_) => "LiteralType",
        TypeNodeKind::TypeQuery(_) => "TypeQuery",
        TypeNodeKind::Conditional { .. } => "ConditionalType",
        TypeNodeKind::Match(_) => "TypeMatch",
        TypeNodeKind::Infer { .. } => "InferType",
        TypeNodeKind::IndexedAccess { .. } => "IndexedAccessType",
        TypeNodeKind::Parenthesized(_) => "ParenthesizedType",
        TypeNodeKind::Mapped(_)
        | TypeNodeKind::TemplateLiteral(_)
        | TypeNodeKind::Function(_)
        | TypeNodeKind::Object(_) => "TypeNode",
        _ => "TypeNode",
    }
}

fn parameter_accepts_node_syntax(world: &World, module: usize, type_node: &TypeNode) -> bool {
    match &type_node.kind {
        TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) => {
            parameter_accepts_node_syntax(world, module, inner)
        }
        TypeNodeKind::Array(element) => parameter_accepts_node_syntax(world, module, element),
        TypeNodeKind::Named { name, .. } => {
            if let Some(canonical) = world.modules[module].types.resolve(type_node) {
                return crate::ast::is_ast_node_type_name(canonical)
                    || canonical == "Node"
                    || canonical == "ReadonlyNode";
            }
            crate::ast::is_ast_node_type_name(&name.name)
                || name.name == "Node"
                || name.name == "ReadonlyNode"
        }
        TypeNodeKind::Qualified { name, .. } => name
            .segments
            .last()
            .is_some_and(|segment| crate::ast::is_ast_node_type_name(&segment.name)),
        _ => false,
    }
}

fn parameter_accepts_node_array_syntax(world: &World, module: usize, type_node: &TypeNode) -> bool {
    match &type_node.kind {
        TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) => {
            parameter_accepts_node_array_syntax(world, module, inner)
        }
        TypeNodeKind::Array(element) => parameter_accepts_node_syntax(world, module, element),
        TypeNodeKind::Named { name, arguments } => {
            if matches!(name.name.as_str(), "Array" | "ReadonlyArray") {
                return arguments
                    .first()
                    .is_some_and(|element| parameter_accepts_node_syntax(world, module, element));
            }
            false
        }
        _ => false,
    }
}

fn promise_static_method(callee: &Expression) -> Option<&'static str> {
    let ExpressionKind::Member {
        object, property, ..
    } = &callee.kind
    else {
        return None;
    };
    let is_promise = match &object.kind {
        ExpressionKind::Identifier(identifier) => identifier.name == "Promise",
        ExpressionKind::Parenthesized(inner) => {
            matches!(&inner.kind, ExpressionKind::Identifier(identifier) if identifier.name == "Promise")
        }
        _ => false,
    };
    if !is_promise {
        return None;
    }
    match property.name.as_str() {
        "resolve" => Some("resolve"),
        "reject" => Some("reject"),
        _ => None,
    }
}

fn semantic_std_canonical(name: &str) -> SemanticCanonical {
    match name {
        "never" => SemanticCanonical::Never,
        "unknown" => SemanticCanonical::Unknown,
        "void" => SemanticCanonical::Void,
        "null" => SemanticCanonical::Null,
        "undefined" => SemanticCanonical::Undefined,
        "Int" => SemanticCanonical::Int,
        "String" => SemanticCanonical::String,
        "Boolean" => SemanticCanonical::Boolean,
        "Float" => SemanticCanonical::Float,
        "Symbol" => SemanticCanonical::Symbol,
        "Object" => SemanticCanonical::Object,
        other => SemanticCanonical::Named(other.to_owned(), Vec::new()),
    }
}

fn semantic_hierarchy(world: &World, module: usize) -> std::rc::Rc<HashMap<String, Vec<String>>> {
    let mut map = HashMap::new();
    if let Some(module_info) = world.modules.get(module) {
        semantic_collect_hierarchy(&module_info.source_file.statements, &mut map);
    }
    std::rc::Rc::new(map)
}

fn semantic_collect_hierarchy(statements: &[Statement], map: &mut HashMap<String, Vec<String>>) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    semantic_collect_hierarchy(std::slice::from_ref(inner), map)
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => semantic_collect_hierarchy(&namespace.body, map),
            StatementKind::Class(class) => {
                let mut bases = Vec::new();
                if let Some(ClassHeritage::Type(ty)) = &class.extends {
                    if let Some(name) = semantic_type_node_name(ty) {
                        bases.push(name);
                    }
                }
                for ty in &class.implements {
                    if let Some(name) = semantic_type_node_name(ty) {
                        bases.push(name);
                    }
                }
                map.insert(class.name.name.clone(), bases);
            }
            StatementKind::Interface(interface) => {
                let bases = interface
                    .extends
                    .iter()
                    .filter_map(semantic_type_node_name)
                    .collect();
                map.insert(interface.name.name.clone(), bases);
            }
            _ => {}
        }
    }
}

fn semantic_type_node_name(type_node: &TypeNode) -> Option<String> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.clone()),
        TypeNodeKind::Qualified { name, .. } => {
            name.segments.last().map(|segment| segment.name.clone())
        }
        TypeNodeKind::Parenthesized(inner) => semantic_type_node_name(inner),
        _ => None,
    }
}

fn semantic_hierarchy_contains(
    hierarchy: &HashMap<String, Vec<String>>,
    source: &str,
    target: &str,
) -> bool {
    let mut stack = vec![source.to_owned()];
    let mut seen = HashSet::new();
    while let Some(name) = stack.pop() {
        if name == target {
            return true;
        }
        if !seen.insert(name.clone()) {
            continue;
        }
        if let Some(bases) = hierarchy.get(&name) {
            stack.extend(bases.iter().cloned());
        }
    }
    false
}

fn semantic_type_alias_declaration<'a>(
    world: &'a World,
    module: usize,
    name: &str,
) -> Option<&'a TypeAliasDeclaration> {
    let module_info = world.modules.get(module)?;
    semantic_find_alias_in(&module_info.source_file.statements, name)
}

fn semantic_find_alias_in<'a>(
    statements: &'a [Statement],
    name: &str,
) -> Option<&'a TypeAliasDeclaration> {
    for statement in statements {
        match &statement.kind {
            StatementKind::TypeAlias(alias) if alias.name.name == name => return Some(alias),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    if let Some(found) = semantic_find_alias_in(std::slice::from_ref(inner), name) {
                        return Some(found);
                    }
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                if let Some(found) = semantic_find_alias_in(&namespace.body, name) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn semantic_canonical_from_type_node(
    world: &World,
    module: usize,
    type_node: &TypeNode,
    visiting: &mut HashSet<String>,
) -> SemanticCanonical {
    match &type_node.kind {
        TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) => {
            semantic_canonical_from_type_node(world, module, inner, visiting)
        }
        TypeNodeKind::Optional(inner) => {
            let inner = semantic_canonical_from_type_node(world, module, inner, visiting);
            normalize_semantic_union(vec![inner, SemanticCanonical::Undefined])
        }
        TypeNodeKind::Array(element) => SemanticCanonical::Named(
            "Array".to_owned(),
            vec![semantic_canonical_from_type_node(
                world, module, element, visiting,
            )],
        ),
        TypeNodeKind::Tuple(elements) => SemanticCanonical::Tuple(
            elements
                .iter()
                .map(|element| semantic_canonical_from_type_node(world, module, element, visiting))
                .collect(),
        ),
        TypeNodeKind::Union(members) => normalize_semantic_union(
            members
                .iter()
                .map(|member| semantic_canonical_from_type_node(world, module, member, visiting))
                .collect(),
        ),
        TypeNodeKind::Intersection(members) => normalize_semantic_intersection(
            members
                .iter()
                .map(|member| semantic_canonical_from_type_node(world, module, member, visiting))
                .collect(),
        ),
        TypeNodeKind::Literal(_) => SemanticCanonical::Literal(type_node_display_name(type_node)),
        TypeNodeKind::TypeQuery(_) | TypeNodeKind::Infer { .. } | TypeNodeKind::Wildcard => {
            SemanticCanonical::Unknown
        }
        TypeNodeKind::Function(function) => {
            let parameters = function
                .parameters
                .iter()
                .map(|parameter| {
                    semantic_canonical_from_type_node(world, module, &parameter.type_node, visiting)
                })
                .collect();
            let return_type =
                semantic_canonical_from_type_node(world, module, &function.type_node, visiting);
            SemanticCanonical::Function(parameters, Box::new(return_type))
        }
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            let name = semantic_type_node_name(type_node).unwrap_or_else(|| "unknown".to_owned());
            let resolved = world
                .modules
                .get(module)
                .and_then(|module_info| module_info.types.resolve(type_node))
                .map(str::to_owned);
            let canonical_name = resolved.clone().unwrap_or_else(|| name.clone());
            if let Some(alias) = semantic_type_alias_declaration(world, module, &name) {
                if visiting.insert(name.clone()) {
                    let expanded = alias
                        .alias_type()
                        .map_or(SemanticCanonical::Unknown, |body| {
                            semantic_canonical_from_type_node(world, module, body, visiting)
                        });
                    visiting.remove(&name);
                    return expanded;
                }
            }
            if resolved.is_none() {
                if let Some(alias) = semantic_type_alias_declaration(world, module, &name) {
                    if visiting.insert(name.clone()) {
                        let expanded = alias
                            .alias_type()
                            .map_or(SemanticCanonical::Unknown, |body| {
                                semantic_canonical_from_type_node(world, module, body, visiting)
                            });
                        visiting.remove(&name);
                        return expanded;
                    }
                }
            }
            let args = arguments
                .iter()
                .map(|argument| {
                    semantic_canonical_from_type_node(world, module, argument, visiting)
                })
                .collect::<Vec<_>>();
            match canonical_name.as_str() {
                "Int" | "String" | "Boolean" | "Float" | "Symbol" | "Object" | "unknown"
                | "never" | "void" | "null" | "undefined"
                    if args.is_empty() =>
                {
                    semantic_std_canonical(&canonical_name)
                }
                "Array" | "ReadonlyArray" if args.len() == 1 => {
                    SemanticCanonical::Named("Array".to_owned(), args)
                }
                other => SemanticCanonical::Named(other.to_owned(), args),
            }
        }
        _ => SemanticCanonical::Other(type_node_display_name(type_node)),
    }
}

fn normalize_semantic_union(mut members: Vec<SemanticCanonical>) -> SemanticCanonical {
    if members
        .iter()
        .any(|member| matches!(member, SemanticCanonical::Unknown))
    {
        return SemanticCanonical::Unknown;
    }
    members.retain(|member| !matches!(member, SemanticCanonical::Never));
    members.sort();
    members.dedup();
    if members.is_empty() {
        return SemanticCanonical::Never;
    }
    if members.len() == 1 {
        return members.remove(0);
    }
    SemanticCanonical::Union(members)
}

fn normalize_semantic_intersection(mut members: Vec<SemanticCanonical>) -> SemanticCanonical {
    if members
        .iter()
        .any(|member| matches!(member, SemanticCanonical::Never))
    {
        return SemanticCanonical::Never;
    }
    members.retain(|member| !matches!(member, SemanticCanonical::Unknown));
    members.sort();
    members.dedup();
    if members.is_empty() {
        return SemanticCanonical::Unknown;
    }
    if members.len() == 1 {
        return members.remove(0);
    }
    SemanticCanonical::Intersection(members)
}

fn semantic_canonical_is_subtype(
    source: &SemanticCanonical,
    target: &SemanticCanonical,
    hierarchy: &HashMap<String, Vec<String>>,
) -> bool {
    if source == target {
        return true;
    }
    if matches!(source, SemanticCanonical::Never) || matches!(target, SemanticCanonical::Unknown) {
        return true;
    }
    match target {
        SemanticCanonical::Union(members) => {
            return members
                .iter()
                .any(|member| semantic_canonical_is_subtype(source, member, hierarchy));
        }
        SemanticCanonical::Intersection(members) => {
            return members
                .iter()
                .all(|member| semantic_canonical_is_subtype(source, member, hierarchy));
        }
        _ => {}
    }
    match source {
        SemanticCanonical::Union(members) => {
            return members
                .iter()
                .all(|member| semantic_canonical_is_subtype(member, target, hierarchy));
        }
        SemanticCanonical::Intersection(members)
            if members
                .iter()
                .any(|member| semantic_canonical_is_subtype(member, target, hierarchy)) =>
        {
            return true;
        }
        _ => {}
    }
    match (source, target) {
        (SemanticCanonical::Literal(display), SemanticCanonical::String)
            if display.starts_with('"') || display.starts_with('\'') =>
        {
            true
        }
        (SemanticCanonical::Literal(display), SemanticCanonical::Int)
            if display
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit() || c == '-') =>
        {
            true
        }
        (SemanticCanonical::Literal(display), SemanticCanonical::Boolean)
            if display == "true" || display == "false" =>
        {
            true
        }
        (SemanticCanonical::Literal(display), SemanticCanonical::Float)
            if display.ends_with('n') =>
        {
            true
        }
        (
            SemanticCanonical::Named(source_name, source_args),
            SemanticCanonical::Named(target_name, target_args),
        ) => {
            semantic_hierarchy_contains(hierarchy, source_name, target_name)
                || (source_name == target_name
                    && source_args.len() == target_args.len()
                    && source_args
                        .iter()
                        .zip(target_args.iter())
                        .all(|(source, target)| {
                            semantic_canonical_is_subtype(source, target, hierarchy)
                        }))
        }
        (SemanticCanonical::Named(_, _), SemanticCanonical::Object)
        | (SemanticCanonical::Tuple(_), SemanticCanonical::Object) => true,
        _ => false,
    }
}

fn semantic_ordering(left: &SemanticTypeValue, right: &SemanticTypeValue) -> &'static str {
    let left_data = left.data.borrow();
    let right_data = right.data.borrow();
    let left_canonical = left_data
        .canonical
        .clone()
        .unwrap_or_else(|| SemanticCanonical::Named(left.display.clone(), Vec::new()));
    let right_canonical = right_data
        .canonical
        .clone()
        .unwrap_or_else(|| SemanticCanonical::Named(right.display.clone(), Vec::new()));
    if left_canonical == right_canonical {
        return "Ordering.Equal";
    }
    let hierarchy = if left_data.hierarchy.is_empty() {
        &right_data.hierarchy
    } else {
        &left_data.hierarchy
    };
    if semantic_canonical_is_subtype(&left_canonical, &right_canonical, hierarchy) {
        "Ordering.Less"
    } else if semantic_canonical_is_subtype(&right_canonical, &left_canonical, hierarchy) {
        "Ordering.Greater"
    } else {
        "Ordering.Unordered"
    }
}

fn semantic_values_equal_values(left: &MacroValue, right: &MacroValue) -> bool {
    match (left, right) {
        (MacroValue::SemanticObject(a), MacroValue::SemanticObject(b)) => {
            let left_data = a.data.borrow();
            let right_data = b.data.borrow();
            let left_canonical = left_data
                .canonical
                .clone()
                .unwrap_or_else(|| SemanticCanonical::Named(a.display.clone(), Vec::new()));
            let right_canonical = right_data
                .canonical
                .clone()
                .unwrap_or_else(|| SemanticCanonical::Named(b.display.clone(), Vec::new()));
            left_canonical == right_canonical
        }
        _ => false,
    }
}

fn semantic_value_canonical(value: &MacroValue) -> Option<SemanticCanonical> {
    match value {
        MacroValue::SemanticObject(object) => {
            Some(
                object.data.borrow().canonical.clone().unwrap_or_else(|| {
                    SemanticCanonical::Named(object.display.clone(), Vec::new())
                }),
            )
        }
        _ => None,
    }
}

fn semantic_type_values_compare(left: &MacroValue, right: &MacroValue) -> Option<&'static str> {
    match (left, right) {
        (MacroValue::SemanticObject(a), MacroValue::SemanticObject(b)) => {
            Some(semantic_ordering(a, b))
        }
        _ => None,
    }
}

fn semantic_hierarchy_for(
    world: &World,
    module: usize,
) -> std::rc::Rc<HashMap<String, Vec<String>>> {
    semantic_hierarchy(world, module)
}

fn make_semantic_type(
    kind: &'static str,
    display: String,
    canonical: SemanticCanonical,
    module: usize,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
    data: SemanticTypeData,
) -> MacroValue {
    let mut data = data;
    data.canonical = Some(canonical);
    data.hierarchy = hierarchy.clone();
    let _ = module;
    MacroValue::SemanticObject(std::rc::Rc::new(SemanticTypeValue {
        kind,
        display,
        data: std::rc::Rc::new(std::cell::RefCell::new(data)),
    }))
}

fn semantic_type_for_type_node(
    world: &World,
    module: usize,
    type_node: &TypeNode,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    let canonical =
        semantic_canonical_from_type_node(world, module, type_node, &mut HashSet::new());
    let display = type_node_display_name(type_node);
    let kind = match &canonical {
        SemanticCanonical::Never
        | SemanticCanonical::Unknown
        | SemanticCanonical::Void
        | SemanticCanonical::Null
        | SemanticCanonical::Undefined => "Keyword",
        SemanticCanonical::Literal(_) => "Literal",
        SemanticCanonical::Union(_) => "Union",
        SemanticCanonical::Intersection(_) => "Intersection",
        SemanticCanonical::Tuple(_) => "Tuple",
        SemanticCanonical::Function(_, _) => "Function",
        SemanticCanonical::Int
        | SemanticCanonical::String
        | SemanticCanonical::Boolean
        | SemanticCanonical::Float
        | SemanticCanonical::Object => "Class",
        SemanticCanonical::Named(name, _) => {
            if semantic_class_declaration(world, module, name).is_some() {
                "Class"
            } else if semantic_interface_declaration(world, module, name).is_some() {
                "Interface"
            } else if semantic_enum_declaration(world, module, name).is_some() {
                "Enum"
            } else {
                "Class"
            }
        }
        _ => "Class",
    };
    make_semantic_type(
        kind,
        display,
        canonical,
        module,
        hierarchy,
        SemanticTypeData {
            name: semantic_type_node_name(type_node),
            ..Default::default()
        },
    )
}

fn semantic_class_declaration<'a>(
    world: &'a World,
    module: usize,
    name: &str,
) -> Option<&'a ClassDeclaration> {
    let module_info = world.modules.get(module)?;
    semantic_find_class_in(&module_info.source_file.statements, name)
}

fn semantic_find_class_in<'a>(
    statements: &'a [Statement],
    name: &str,
) -> Option<&'a ClassDeclaration> {
    for statement in statements {
        match &statement.kind {
            StatementKind::Class(class) if class.name.name == name => return Some(class),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    if let Some(found) = semantic_find_class_in(std::slice::from_ref(inner), name) {
                        return Some(found);
                    }
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                if let Some(found) = semantic_find_class_in(&namespace.body, name) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn semantic_interface_declaration<'a>(
    world: &'a World,
    module: usize,
    name: &str,
) -> Option<&'a InterfaceDeclaration> {
    let module_info = world.modules.get(module)?;
    semantic_find_interface_in(&module_info.source_file.statements, name)
}

fn semantic_find_interface_in<'a>(
    statements: &'a [Statement],
    name: &str,
) -> Option<&'a InterfaceDeclaration> {
    for statement in statements {
        match &statement.kind {
            StatementKind::Interface(interface) if interface.name.name == name => {
                return Some(interface)
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    if let Some(found) =
                        semantic_find_interface_in(std::slice::from_ref(inner), name)
                    {
                        return Some(found);
                    }
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                if let Some(found) = semantic_find_interface_in(&namespace.body, name) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn semantic_enum_declaration<'a>(
    world: &'a World,
    module: usize,
    name: &str,
) -> Option<&'a EnumDeclaration> {
    let module_info = world.modules.get(module)?;
    semantic_find_enum_in(&module_info.source_file.statements, name)
}

fn semantic_find_enum_in<'a>(
    statements: &'a [Statement],
    name: &str,
) -> Option<&'a EnumDeclaration> {
    for statement in statements {
        match &statement.kind {
            StatementKind::Enum(declaration) if declaration.name.name == name => {
                return Some(declaration)
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    if let Some(found) = semantic_find_enum_in(std::slice::from_ref(inner), name) {
                        return Some(found);
                    }
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                if let Some(found) = semantic_find_enum_in(&namespace.body, name) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn semantic_member_type_from_class(
    world: &World,
    module: usize,
    member: &ClassMember,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> Option<(String, MacroValue, bool, bool, bool, bool, u8)> {
    let access = |modifiers: &MemberModifiers| match modifiers.access {
        Some(AccessModifier::Private) => 3,
        Some(AccessModifier::Protected) => 2,
        Some(AccessModifier::Public) => 1,
        None => 1,
    };
    match &member.kind {
        ClassMemberKind::Field(field) => {
            let name = field.name.as_identifier().map(|id| id.name.clone())?;
            let ty = if let Some(type_node) = &field.type_node {
                semantic_type_for_type_node(world, module, type_node, hierarchy)
            } else if let Some(initializer) = &field.initializer {
                semantic_type_for_expression(world, module, initializer, hierarchy)
            } else {
                semantic_unknown_type(module, hierarchy)
            };
            Some((
                name,
                ty,
                field.modifiers.is_static,
                field.modifiers.is_readonly,
                field.optional,
                false,
                access(&field.modifiers),
            ))
        }
        ClassMemberKind::Method(method) => {
            let name = method.name.as_identifier().map(|id| id.name.clone())?;
            let ty = semantic_function_type(
                world,
                module,
                &method.parameters,
                method.return_type.as_ref(),
                method.is_async,
                hierarchy,
            );
            Some((
                name,
                ty,
                method.modifiers.is_static,
                false,
                false,
                true,
                access(&method.modifiers),
            ))
        }
        ClassMemberKind::Getter(getter) => {
            let name = getter.name.as_identifier().map(|id| id.name.clone())?;
            let ty = getter.return_type.as_ref().map_or_else(
                || semantic_unknown_type(module, hierarchy),
                |ty| semantic_type_for_type_node(world, module, ty, hierarchy),
            );
            Some((
                name,
                ty,
                getter.modifiers.is_static,
                false,
                false,
                false,
                access(&getter.modifiers),
            ))
        }
        ClassMemberKind::Setter(setter) => {
            let name = setter.name.as_identifier().map(|id| id.name.clone())?;
            let ty = setter
                .parameters
                .first()
                .and_then(|p| p.type_node.as_ref())
                .map_or_else(
                    || semantic_unknown_type(module, hierarchy),
                    |ty| semantic_type_for_type_node(world, module, ty, hierarchy),
                );
            Some((
                name,
                ty,
                setter.modifiers.is_static,
                false,
                false,
                false,
                access(&setter.modifiers),
            ))
        }
        _ => None,
    }
}

fn semantic_member_type_from_interface(
    world: &World,
    module: usize,
    member: &InterfaceMember,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> Option<(String, MacroValue, bool, bool, bool, bool, u8)> {
    match &member.kind {
        InterfaceMemberKind::Field(field) => {
            let name = field.name.as_identifier().map(|id| id.name.clone())?;
            let ty = semantic_type_for_type_node(world, module, &field.type_node, hierarchy);
            Some((
                name,
                ty,
                field.modifiers.is_static,
                field.modifiers.is_readonly,
                field.optional,
                false,
                1,
            ))
        }
        InterfaceMemberKind::Method(method) => {
            let name = method.name.as_identifier().map(|id| id.name.clone())?;
            let ty = semantic_function_type(
                world,
                module,
                &method.parameters,
                method.return_type.as_ref(),
                method.is_async,
                hierarchy,
            );
            Some((name, ty, false, false, method.optional, true, 1))
        }
        _ => None,
    }
}

fn semantic_function_type(
    world: &World,
    module: usize,
    parameters: &[Parameter],
    return_type: Option<&TypeNode>,
    is_async: bool,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    let parameter_values = parameters
        .iter()
        .map(|parameter| {
            parameter.type_node.as_ref().map_or_else(
                || semantic_unknown_type(module, hierarchy),
                |ty| semantic_type_for_type_node(world, module, ty, hierarchy),
            )
        })
        .collect::<Vec<_>>();
    let return_value = return_type.map_or_else(
        || semantic_unknown_type(module, hierarchy),
        |ty| semantic_type_for_type_node(world, module, ty, hierarchy),
    );
    let parameter_canonicals = parameter_values
        .iter()
        .filter_map(semantic_value_canonical)
        .collect::<Vec<_>>();
    let return_canonical =
        semantic_value_canonical(&return_value).unwrap_or(SemanticCanonical::Unknown);
    let canonical = SemanticCanonical::Function(parameter_canonicals, Box::new(return_canonical));
    let parameters = parameter_values
        .iter()
        .filter_map(|value| match value {
            MacroValue::SemanticObject(object) => Some(object.clone()),
            _ => None,
        })
        .collect();
    let return_ty = match return_value {
        MacroValue::SemanticObject(object) => Some(object),
        _ => None,
    };
    make_semantic_type(
        "Function",
        "Function".to_owned(),
        canonical,
        module,
        hierarchy,
        SemanticTypeData {
            is_async,
            parameters,
            return_type: return_ty,
            ..Default::default()
        },
    )
}

fn semantic_unknown_type(
    module: usize,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    make_semantic_type(
        "Keyword",
        "unknown".to_owned(),
        SemanticCanonical::Unknown,
        module,
        hierarchy,
        SemanticTypeData {
            name: Some("unknown".to_owned()),
            ..Default::default()
        },
    )
}

fn semantic_type_for_class(
    world: &World,
    module: usize,
    class: &ClassDeclaration,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    let members = class
        .members
        .iter()
        .filter_map(|member| {
            let (name, ty, is_static, is_readonly, is_optional, is_method, access) =
                semantic_member_type_from_class(world, module, member, hierarchy)?;
            let canonical = semantic_value_canonical(&ty).unwrap_or(SemanticCanonical::Unknown);
            Some(SemanticMember {
                name,
                ty: std::rc::Rc::new(SemanticTypeValue {
                    kind: "Type",
                    display: "Type".to_owned(),
                    data: std::rc::Rc::new(std::cell::RefCell::new(SemanticTypeData {
                        canonical: Some(canonical),
                        hierarchy: hierarchy.clone(),
                        ..Default::default()
                    })),
                }),
                is_static,
                is_readonly,
                is_optional,
                is_method,
                access,
                declaration: Some(MacroNode::ClassMember(member.clone())),
            })
        })
        .collect::<Vec<_>>();
    let _ = members;
    let canonical = SemanticCanonical::Named(class.name.name.clone(), Vec::new());
    let node = MacroNode::Statement(Box::new(Statement {
        span: class.span,
        kind: StatementKind::Class(class.clone()),
    }));
    make_semantic_type(
        "Class",
        class.name.name.clone(),
        canonical,
        module,
        hierarchy,
        SemanticTypeData {
            name: Some(class.name.name.clone()),
            declaration: Some(node),
            hierarchy: hierarchy.clone(),
            ..Default::default()
        },
    )
}

fn semantic_type_for_interface(
    world: &World,
    module: usize,
    interface: &InterfaceDeclaration,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    let _ = (world, interface, hierarchy);
    let canonical = SemanticCanonical::Named(interface.name.name.clone(), Vec::new());
    let node = MacroNode::Statement(Box::new(Statement {
        span: interface.span,
        kind: StatementKind::Interface(interface.clone()),
    }));
    make_semantic_type(
        "Interface",
        interface.name.name.clone(),
        canonical,
        module,
        hierarchy,
        SemanticTypeData {
            name: Some(interface.name.name.clone()),
            declaration: Some(node),
            hierarchy: hierarchy.clone(),
            ..Default::default()
        },
    )
}

fn semantic_type_for_enum(
    module: usize,
    declaration: &EnumDeclaration,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    let canonical = SemanticCanonical::Named(declaration.name.name.clone(), Vec::new());
    let node = MacroNode::Statement(Box::new(Statement {
        span: declaration.span,
        kind: StatementKind::Enum(declaration.clone()),
    }));
    make_semantic_type(
        "Enum",
        declaration.name.name.clone(),
        canonical,
        module,
        hierarchy,
        SemanticTypeData {
            name: Some(declaration.name.name.clone()),
            declaration: Some(node),
            is_tagged: declaration
                .members
                .iter()
                .any(|member| member.fields.is_some()),
            hierarchy: hierarchy.clone(),
            ..Default::default()
        },
    )
}

fn semantic_type_for_expression(
    world: &World,
    module: usize,
    expression: &Expression,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    let simple = |canonical: SemanticCanonical, display: &str, kind: &'static str| {
        make_semantic_type(
            kind,
            display.to_owned(),
            canonical,
            module,
            hierarchy,
            SemanticTypeData::default(),
        )
    };
    match &expression.kind {
        ExpressionKind::IntLiteral(_) => simple(SemanticCanonical::Int, "Int", "Class"),
        ExpressionKind::FloatLiteral(_) => simple(SemanticCanonical::Float, "Float", "Class"),
        ExpressionKind::StringLiteral(_) | ExpressionKind::Template(_) => {
            simple(SemanticCanonical::String, "String", "Class")
        }
        ExpressionKind::BooleanLiteral(_) => simple(SemanticCanonical::Boolean, "Boolean", "Class"),
        ExpressionKind::NullLiteral => simple(SemanticCanonical::Null, "null", "Keyword"),
        ExpressionKind::UndefinedLiteral => {
            simple(SemanticCanonical::Undefined, "undefined", "Keyword")
        }
        ExpressionKind::Parenthesized(inner) => {
            semantic_type_for_expression(world, module, inner, hierarchy)
        }
        ExpressionKind::Await(inner) => {
            let inner_type = semantic_type_for_expression(world, module, inner, hierarchy);
            if let MacroValue::SemanticObject(object) = inner_type {
                let canonical = object.data.borrow().canonical.clone();
                if let Some(SemanticCanonical::Named(name, args)) = canonical {
                    if name == "Promise" && args.len() == 1 {
                        return make_semantic_type(
                            "Type",
                            args[0].clone_display(),
                            args[0].clone(),
                            module,
                            hierarchy,
                            SemanticTypeData::default(),
                        );
                    }
                }
                return MacroValue::SemanticObject(object);
            }
            semantic_unknown_type(module, hierarchy)
        }
        ExpressionKind::ArrayLiteral(elements) => {
            let mut member_types = Vec::new();
            for element in elements {
                if let ArrayElement::Expression(element) = element {
                    let element_type =
                        semantic_type_for_expression(world, module, element, hierarchy);
                    if let Some(canonical) = semantic_value_canonical(&element_type) {
                        member_types.push(canonical);
                    }
                }
            }
            let element = normalize_semantic_union(member_types);
            simple(
                SemanticCanonical::Named("Array".to_owned(), vec![element]),
                "Array",
                "Class",
            )
        }
        ExpressionKind::Identifier(identifier) => {
            if let Some((target_module, statement)) =
                semantic_resolve_declaration(world, module, &identifier.name)
            {
                return semantic_type_for_statement(world, target_module, &statement, hierarchy);
            }
            semantic_unknown_type(module, hierarchy)
        }
        ExpressionKind::As { type_node, .. } => {
            semantic_type_for_type_node(world, module, type_node, hierarchy)
        }
        ExpressionKind::Conditional {
            when_true,
            when_false,
            ..
        } => {
            let left = semantic_type_for_expression(world, module, when_true, hierarchy);
            let right = semantic_type_for_expression(world, module, when_false, hierarchy);
            if let (Some(a), Some(b)) = (
                semantic_value_canonical(&left),
                semantic_value_canonical(&right),
            ) {
                let canonical = normalize_semantic_union(vec![a, b]);
                let display = match &canonical {
                    SemanticCanonical::Union(_) => "Union".to_owned(),
                    other => format!("{other:?}"),
                };
                return make_semantic_type(
                    "Union",
                    display,
                    canonical,
                    module,
                    hierarchy,
                    SemanticTypeData::default(),
                );
            }
            left
        }
        ExpressionKind::Binary {
            operator,
            left,
            right,
        } => {
            use BinaryOperator::*;
            match operator {
                Equal | StrictEqual | NotEqual | StrictNotEqual | Less | LessEqual | Greater
                | GreaterEqual => simple(SemanticCanonical::Boolean, "Boolean", "Class"),
                Add => {
                    let left_type = semantic_type_for_expression(world, module, left, hierarchy);
                    let right_type = semantic_type_for_expression(world, module, right, hierarchy);
                    if matches!(
                        semantic_value_canonical(&left_type),
                        Some(SemanticCanonical::String)
                    ) || matches!(
                        semantic_value_canonical(&right_type),
                        Some(SemanticCanonical::String)
                    ) {
                        simple(SemanticCanonical::String, "String", "Class")
                    } else {
                        simple(SemanticCanonical::Int, "Int", "Class")
                    }
                }
                _ => simple(SemanticCanonical::Int, "Int", "Class"),
            }
        }
        _ => semantic_unknown_type(module, hierarchy),
    }
}

impl SemanticCanonical {
    fn clone_display(&self) -> String {
        format!("{self:?}")
    }
}

fn semantic_type_for_statement(
    world: &World,
    module: usize,
    statement: &Statement,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    match &statement.kind {
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                semantic_type_for_statement(world, module, inner, hierarchy)
            }
            _ => semantic_unknown_type(module, hierarchy),
        },
        StatementKind::Class(class) => semantic_type_for_class(world, module, class, hierarchy),
        StatementKind::Interface(interface) => {
            semantic_type_for_interface(world, module, interface, hierarchy)
        }
        StatementKind::Enum(declaration) => semantic_type_for_enum(module, declaration, hierarchy),
        StatementKind::Function(function) => semantic_function_type(
            world,
            module,
            &function.parameters,
            function.return_type.as_ref(),
            function.is_async,
            hierarchy,
        ),
        StatementKind::TypeAlias(alias) => match alias.body {
            TypeAliasBody::Alias(ref type_node) => {
                semantic_type_for_type_node(world, module, type_node, hierarchy)
            }
            TypeAliasBody::Computation(_) => semantic_unknown_type(module, hierarchy),
        },
        StatementKind::Variable(variable) => {
            if let Some(declaration) = variable.declarations.first() {
                if let Some(type_node) = &declaration.type_node {
                    return semantic_type_for_type_node(world, module, type_node, hierarchy);
                }
                if let Some(initializer) = &declaration.initializer {
                    return semantic_type_for_expression(world, module, initializer, hierarchy);
                }
            }
            semantic_unknown_type(module, hierarchy)
        }
        StatementKind::Namespace(_)
        | StatementKind::Macro(_)
        | StatementKind::Annotation(_)
        | StatementKind::DeclareGlobal(_) => MacroValue::Undefined,
        StatementKind::Expression(expression) => {
            semantic_type_for_expression(world, module, &expression.expression, hierarchy)
        }
        _ => MacroValue::Undefined,
    }
}

fn semantic_find_declaration_in(statements: &[Statement], name: &str) -> Option<Statement> {
    for statement in statements {
        match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    if let Some(found) =
                        semantic_find_declaration_in(std::slice::from_ref(inner), name)
                    {
                        return Some(found);
                    }
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                if namespace
                    .name
                    .segments
                    .last()
                    .is_some_and(|segment| segment.name == name)
                {
                    return Some(statement.clone());
                }
                if let Some(found) = semantic_find_declaration_in(&namespace.body, name) {
                    return Some(found);
                }
            }
            StatementKind::DeclareGlobal(global) => {
                if let Some(found) = semantic_find_declaration_in(&global.body, name) {
                    return Some(found);
                }
            }
            StatementKind::Class(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::Interface(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::Enum(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::Function(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::TypeAlias(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::Macro(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::Annotation(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::Variable(variable)
                if variable.declarations.iter().any(|declaration| {
                    declaration
                        .pattern
                        .as_identifier()
                        .is_some_and(|identifier| identifier.name == name)
                }) =>
            {
                return Some(statement.clone());
            }
            _ => {}
        }
    }
    None
}

fn semantic_import_specifier_for(world: &World, module: usize, name: &str) -> Option<String> {
    let module_info = world.modules.get(module)?;
    semantic_find_import_specifier(&module_info.source_file.statements, name)
}

fn semantic_find_import_specifier(statements: &[Statement], name: &str) -> Option<String> {
    for statement in statements {
        match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    if let Some(found) =
                        semantic_find_import_specifier(std::slice::from_ref(inner), name)
                    {
                        return Some(found);
                    }
                }
                ExportKind::Named {
                    source: Some(source),
                    ..
                }
                | ExportKind::All { source, .. } => {
                    let _ = source;
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                if let Some(found) = semantic_find_import_specifier(&namespace.body, name) {
                    return Some(found);
                }
            }
            StatementKind::Import(import) => {
                if import
                    .default_import
                    .as_ref()
                    .is_some_and(|id| id.name == name)
                    || import
                        .namespace_import
                        .as_ref()
                        .is_some_and(|id| id.name == name)
                {
                    return Some(import.source.value.clone());
                }
                for specifier in &import.named_imports {
                    let local = specifier
                        .local
                        .as_ref()
                        .map(|id| id.name.as_str())
                        .unwrap_or_else(|| match &specifier.imported {
                            ModuleExportName::Identifier(identifier) => identifier.name.as_str(),
                            ModuleExportName::String(literal) => literal.value.as_str(),
                        });
                    if local == name {
                        return Some(import.source.value.clone());
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn semantic_module_index(world: &World, from_module: usize, specifier: &str) -> Option<usize> {
    if let Some(module) = world
        .modules
        .iter()
        .enumerate()
        .find(|(_, module)| module.specifier == specifier)
    {
        return Some(module.0);
    }
    let base = world
        .modules
        .get(from_module)
        .and_then(|module| module.path.as_deref());
    let resolved = base.and_then(|base| resolve_relative_module_path(base, specifier));
    resolved.and_then(|path| {
        world
            .modules
            .iter()
            .enumerate()
            .find(|(_, module)| module.path.as_ref() == Some(&path))
            .map(|(index, _)| index)
    })
}

fn semantic_resolve_declaration(
    world: &World,
    module: usize,
    name: &str,
) -> Option<(usize, Statement)> {
    semantic_resolve_declaration_inner(world, module, name, &mut HashSet::new())
}

fn semantic_resolve_declaration_inner(
    world: &World,
    module: usize,
    name: &str,
    visiting: &mut HashSet<(usize, String)>,
) -> Option<(usize, Statement)> {
    if !visiting.insert((module, name.to_owned())) {
        return None;
    }
    let module_info = world.modules.get(module)?;
    if let Some(statement) = semantic_find_declaration_in(&module_info.source_file.statements, name)
    {
        return Some((module, statement));
    }
    // Follow export specifiers / re-exports that locally define a name.
    for statement in &module_info.source_file.statements {
        if let StatementKind::Export(export) = &statement.kind {
            match &export.kind {
                ExportKind::Named {
                    specifiers, source, ..
                } => {
                    for specifier in specifiers {
                        let local_name = module_export_name(&specifier.local);
                        if local_name == name {
                            let exported = specifier
                                .exported
                                .as_ref()
                                .map(module_export_name)
                                .unwrap_or_else(|| local_name.clone());
                            if let Some(source) = source {
                                if let Some(target) =
                                    semantic_module_index(world, module, &source.value)
                                {
                                    if let Some(found) = semantic_resolve_declaration_inner(
                                        world, target, &exported, visiting,
                                    ) {
                                        return Some(found);
                                    }
                                }
                            } else if let Some(local) = semantic_resolve_declaration_inner(
                                world,
                                module,
                                &local_name,
                                visiting,
                            ) {
                                return Some(local);
                            }
                        }
                    }
                }
                ExportKind::All { source, .. } => {
                    if let Some(target) = semantic_module_index(world, module, &source.value) {
                        if let Some(found) =
                            semantic_resolve_declaration_inner(world, target, name, visiting)
                        {
                            return Some(found);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(specifier) = semantic_import_specifier_for(world, module, name) {
        if let Some(target) = semantic_module_index(world, module, &specifier) {
            return semantic_resolve_declaration_inner(world, target, name, visiting);
        }
    }
    None
}

fn semantic_annotation_is_inherited(annotation: &Annotation, world: &World, module: usize) -> bool {
    let name = annotation
        .name
        .segments
        .last()
        .map(|segment| segment.name.as_str())
        .unwrap_or_default();
    if name == "Inherited" {
        return true;
    }
    let Some((target_module, statement)) = semantic_resolve_declaration(world, module, name) else {
        return false;
    };
    let StatementKind::Annotation(declaration) = &statement.kind else {
        return false;
    };
    let _ = target_module;
    declaration.annotations.iter().any(|item| {
        item.name
            .segments
            .last()
            .is_some_and(|segment| segment.name == "Inherited")
    })
}

fn semantic_filter_annotations(
    annotations: &[Annotation],
    world: &World,
    module: usize,
    inherited_only: bool,
) -> Vec<Annotation> {
    annotations
        .iter()
        .filter(|annotation| resolve_annotation_macro(world, module, annotation).is_none())
        .filter(|annotation| {
            !inherited_only || semantic_annotation_is_inherited(annotation, world, module)
        })
        .cloned()
        .collect()
}

fn semantic_collect_annotations(
    world: &World,
    module: usize,
    node: &MacroNode,
    current_module: usize,
    inherited_only: bool,
) -> Vec<Annotation> {
    let _ = (module, current_module);
    let mut result = Vec::new();
    match node {
        MacroNode::Statement(statement) => match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    return semantic_collect_annotations(
                        world,
                        module,
                        &MacroNode::Statement(inner.clone()),
                        current_module,
                        inherited_only,
                    );
                }
                _ => {}
            },
            StatementKind::Class(class) => {
                result.extend(semantic_filter_annotations(
                    &class.annotations,
                    world,
                    module,
                    inherited_only,
                ));
                if !inherited_only {
                    // Inherited class annotations are propagated from base classes.
                    let mut base_names = Vec::new();
                    if let Some(ClassHeritage::Type(ty)) = &class.extends {
                        if let Some(name) = semantic_type_node_name(ty) {
                            base_names.push(name);
                        }
                    }
                    for base in base_names {
                        if let Some((base_module, statement)) =
                            semantic_resolve_declaration(world, module, &base)
                        {
                            let inherited = semantic_collect_annotations(
                                world,
                                base_module,
                                &MacroNode::Statement(Box::new(statement)),
                                base_module,
                                true,
                            );
                            for annotation in inherited {
                                if !result.contains(&annotation) {
                                    result.push(annotation);
                                }
                            }
                        }
                    }
                }
            }
            StatementKind::Interface(interface) => {
                result.extend(semantic_filter_annotations(
                    &interface.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::Enum(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::Function(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::TypeAlias(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::Namespace(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::Import(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::Annotation(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::Macro(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            _ => {}
        },
        MacroNode::ClassMember(member) => {
            result.extend(semantic_filter_annotations(
                &member.annotations,
                world,
                module,
                inherited_only,
            ));
        }
        MacroNode::InterfaceMember(member) => {
            result.extend(semantic_filter_annotations(
                &member.annotations,
                world,
                module,
                inherited_only,
            ));
        }
        MacroNode::Parameter(parameter) => {
            result.extend(semantic_filter_annotations(
                &parameter.annotations,
                world,
                module,
                inherited_only,
            ));
        }
        _ => {}
    }
    result
}

fn semantic_static_import_exists(world: &World, module: usize, specifier: &str) -> bool {
    let Some(module_info) = world.modules.get(module) else {
        return false;
    };
    semantic_statements_import(&module_info.source_file.statements, specifier)
}

fn semantic_statements_import(statements: &[Statement], specifier: &str) -> bool {
    for statement in statements {
        match &statement.kind {
            StatementKind::Import(import) if import.source.value == specifier => return true,
            StatementKind::Export(export) => {
                if let ExportKind::Named {
                    source: Some(source),
                    ..
                } = &export.kind
                {
                    if source.value == specifier {
                        return true;
                    }
                }
                if let ExportKind::All { source, .. } = &export.kind {
                    if source.value == specifier {
                        return true;
                    }
                }
                match &export.kind {
                    ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner)
                        if semantic_statements_import(std::slice::from_ref(inner), specifier) =>
                    {
                        return true;
                    }
                    _ => {}
                }
            }
            StatementKind::Namespace(namespace)
                if semantic_statements_import(&namespace.body, specifier) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn validate_macro_target(
    world: &World,
    module: usize,
    declaration: &MacroDeclaration,
    target: &MacroValue,
    invocation_span: Span,
) -> MacroResult<()> {
    let Some(parameter) = declaration.parameters.first() else {
        return Err(MacroError::new(
            declaration.span,
            "macro-target-mismatch",
            "macro declarations require a target parameter",
        ));
    };
    let Some(type_node) = &parameter.type_node else {
        return Err(MacroError::new(
            parameter.span,
            "macro-target-mismatch",
            "the first macro parameter must declare an AST node type",
        ));
    };
    let types = MacroParameterTypes {
        allow_unconstrained: false,
        ..MacroParameterTypes::new(&world.modules[module].types, &declaration.type_parameters)
    };
    if types.matches(target, type_node) {
        Ok(())
    } else {
        Err(MacroError::new(
            invocation_span,
            "macro-target-mismatch",
            format!(
                "macro `{}` expects a {} target, but `{}` was provided",
                declaration.name.name,
                type_node_display_name(type_node),
                target.type_description()
            ),
        ))
    }
}

fn validate_macro_return(
    world: &World,
    module: usize,
    declaration: &MacroDeclaration,
    value: &MacroValue,
) -> MacroResult<()> {
    let Some(return_type) = &declaration.return_type else {
        return Ok(());
    };
    let types =
        MacroParameterTypes::new(&world.modules[module].types, &declaration.type_parameters);
    let expected_type = if declaration.is_async {
        match &return_type.kind {
            TypeNodeKind::Named { name, arguments } if name.name == "Promise" => arguments.first(),
            TypeNodeKind::Qualified { name, arguments }
                if name
                    .segments
                    .last()
                    .is_some_and(|segment| segment.name == "Promise") =>
            {
                arguments.first()
            }
            _ => None,
        }
    } else {
        Some(return_type)
    };
    if expected_type.is_some_and(|expected| types.matches(value, expected)) {
        Ok(())
    } else {
        Err(MacroError::new(
            return_type.span,
            "macro-return-type",
            format!(
                "macro `{}` returned {}, which does not match its declared {} return type",
                declaration.name.name,
                value.type_description(),
                type_node_display_name(return_type)
            ),
        ))
    }
}

struct MacroParameterTypes<'a> {
    bindings: &'a CastBindings,
    namespace: &'a str,
    parameters: HashMap<&'a str, Option<&'a TypeNode>>,
    defaults: &'a [TypeParameter],
    parent: Option<&'a Self>,
    allow_unconstrained: bool,
}

impl<'a> MacroParameterTypes<'a> {
    fn new(bindings: &'a CastBindings, type_parameters: &'a [TypeParameter]) -> Self {
        Self {
            bindings,
            namespace: "",
            parameters: type_parameters
                .iter()
                .map(|parameter| (parameter.name.name.as_str(), parameter.constraint.as_ref()))
                .collect(),
            defaults: &[],
            parent: None,
            allow_unconstrained: true,
        }
    }

    fn matches(&self, value: &MacroValue, ty: &TypeNode) -> bool {
        let mut union_budget = MAX_EXECUTION_STEPS;
        self.matches_type(value, ty, 0, &mut union_budget)
    }

    fn matches_type(
        &self,
        value: &MacroValue,
        ty: &TypeNode,
        depth: usize,
        union_budget: &mut usize,
    ) -> bool {
        if depth >= MAX_MACRO_CALL_DEPTH {
            return false;
        }
        let depth = depth + 1;
        let (name, arguments) = match &ty.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(constraint) = self.parameters.get(name.name.as_str()) {
                    return constraint.map_or(self.allow_unconstrained, |ty| {
                        self.parent
                            .unwrap_or(self)
                            .matches_type(value, ty, depth, union_budget)
                    });
                }
                if let Some(parameter) = self.defaults.iter().find(|p| p.name.name == name.name) {
                    return parameter.default.as_ref().is_some_and(|default| {
                        self.matches_type(value, default, depth, union_budget)
                    });
                }
                (Cow::Borrowed(name.name.as_str()), arguments)
            }
            TypeNodeKind::Qualified { name, arguments } => {
                (Cow::Owned(entity_name_path(name)), arguments)
            }
            TypeNodeKind::Array(element) => {
                return self.matches_elements(value, element, depth, union_budget)
            }
            TypeNodeKind::Readonly(inner) | TypeNodeKind::Parenthesized(inner) => {
                return self.matches_type(value, inner, depth, union_budget)
            }
            TypeNodeKind::Optional(inner) => {
                return matches!(value, MacroValue::Undefined)
                    || self.matches_type(value, inner, depth, union_budget)
            }
            TypeNodeKind::Literal(literal) => {
                return crate::evaluation::CastValue::matches_literal(value, literal)
            }
            TypeNodeKind::Tuple(elements) => {
                let Some(array) = value.as_array() else {
                    return false;
                };
                let values = array.snapshot();
                for (index, element) in elements.iter().enumerate() {
                    let (element, optional) = match &element.kind {
                        TypeNodeKind::NamedTupleElement {
                            type_node,
                            optional,
                            ..
                        } => (type_node.as_ref(), *optional),
                        TypeNodeKind::Optional(inner) => (inner.as_ref(), true),
                        _ => (element, false),
                    };
                    if let TypeNodeKind::Rest(rest) = &element.kind {
                        let tail = MacroValue::Array(
                            values.get(index..).unwrap_or_default().to_vec().into(),
                        );
                        return self.matches_type(&tail, rest, depth, union_budget);
                    }
                    match values.get(index) {
                        None | Some(MacroValue::Undefined) if optional => {}
                        Some(item) if self.matches_type(item, element, depth, union_budget) => {}
                        _ => return false,
                    }
                }
                return values.len() <= elements.len();
            }
            TypeNodeKind::Union(members) => {
                if *union_budget == 0 {
                    return false;
                }
                *union_budget -= 1;
                return members
                    .iter()
                    .any(|member| self.matches_type(value, member, depth, union_budget));
            }
            TypeNodeKind::Intersection(members) => {
                return members
                    .iter()
                    .all(|member| self.matches_type(value, member, depth, union_budget));
            }
            _ => return false,
        };
        match self.bindings.lookup(&name, self.namespace) {
            Some(MacroTypeBinding::Standard("Array" | "ReadonlyArray")) => {
                matches!(arguments.as_slice(), [element] if self.matches_elements(value, element, depth, union_budget))
            }
            Some(MacroTypeBinding::Standard("Optional")) => {
                let [inner] = arguments.as_slice() else {
                    return false;
                };
                matches!(value, MacroValue::Undefined)
                    || self.matches_type(value, inner, depth, union_budget)
            }
            Some(MacroTypeBinding::Standard("Nullable")) => {
                let [inner] = arguments.as_slice() else {
                    return false;
                };
                matches!(value, MacroValue::Null)
                    || self.matches_type(value, inner, depth, union_budget)
            }
            Some(MacroTypeBinding::Standard("Nullish")) => {
                let [inner] = arguments.as_slice() else {
                    return false;
                };
                matches!(value, MacroValue::Null | MacroValue::Undefined)
                    || self.matches_type(value, inner, depth, union_budget)
            }
            Some(MacroTypeBinding::Standard(canonical)) => {
                macro_value_matches_named_type(value, canonical)
            }
            Some(MacroTypeBinding::Alias(qualified, alias)) => {
                let Some(alias_type) = alias.alias_type() else {
                    return false;
                };
                if arguments.len() > alias.type_parameters.len() {
                    return false;
                }
                let mut scope = MacroParameterTypes {
                    bindings: self.bindings,
                    namespace: qualified.rsplit_once('.').map_or("", |(ns, _)| ns),
                    parameters: HashMap::new(),
                    defaults: &alias.type_parameters,
                    parent: Some(self),
                    allow_unconstrained: self.allow_unconstrained,
                };
                for (index, parameter) in alias.type_parameters.iter().enumerate() {
                    if let Some(argument) = arguments.get(index) {
                        scope
                            .parameters
                            .insert(&parameter.name.name, Some(argument));
                    } else if parameter.default.is_none() {
                        return false;
                    }
                }
                scope.matches_type(value, alias_type, depth, union_budget)
            }
            Some(MacroTypeBinding::External(..)) => {
                crate::evaluation::matches_cast(value, ty, self.bindings, |_| false)
                    .unwrap_or(false)
            }
            None => match name.as_ref() {
                "void" => matches!(value, MacroValue::Void | MacroValue::Undefined),
                "unknown" => self.allow_unconstrained,
                type_name => primitive_macro_value_matches(value, type_name),
            },
        }
    }

    fn matches_elements(
        &self,
        value: &MacroValue,
        element: &TypeNode,
        depth: usize,
        union_budget: &mut usize,
    ) -> bool {
        value.as_array().is_some_and(|array| {
            array
                .snapshot()
                .iter()
                .all(|item| self.matches_type(item, element, depth, union_budget))
        })
    }
}

fn primitive_macro_value_matches(value: &MacroValue, type_name: &str) -> bool {
    match value {
        MacroValue::Null => type_name == "null",
        MacroValue::Undefined => type_name == "undefined",
        MacroValue::Context => type_name == "MacroContext",
        MacroValue::SourceFile(_) => type_name == "SourceFile",
        MacroValue::TypeChecker(_) => type_name == "TypeChecker",
        _ => false,
    }
}

fn macro_value_matches_named_type(value: &MacroValue, type_name: &str) -> bool {
    match value {
        MacroValue::Node(MacroNode::SourceFile(_)) => type_name == "SourceFile",
        MacroValue::Node(node) => node_matches_type_name(node, type_name),
        MacroValue::String(_) | MacroValue::UnpairedString(_) => type_name == "String",
        MacroValue::Float(_) => type_name == "Float",
        MacroValue::Boolean(_) => type_name == "Boolean",
        MacroValue::Int(_) => type_name == "Int",
        MacroValue::Null => type_name == "null",
        MacroValue::Undefined => type_name == "undefined",
        MacroValue::Context => type_name == "MacroContext",
        MacroValue::SourceFile(_) => type_name == "SourceFile",
        MacroValue::TypeChecker(_) => type_name == "TypeChecker",
        MacroValue::SemanticObject(_) => type_name == "Type",
        MacroValue::Diagnostic(_) => type_name == "Diagnostic",
        _ => false,
    }
}

pub(crate) fn node_matches_type_name(node: &MacroNode, expected: &str) -> bool {
    if crate::ast::is_ast_readonly_node_type_name(expected) {
        return node_matches_type_name(node, expected.trim_start_matches("Readonly"));
    }
    let actual = node.syntax_kind().as_str();
    if expected == "QualifiedName" {
        return matches!(node, MacroNode::Type(type_node) if matches!(type_node.kind, TypeNodeKind::Qualified { .. }));
    }
    if expected == "Interpolation" {
        return matches!(node, MacroNode::Expression(_));
    }
    actual == expected
        || type_name_alias_matches(actual, expected)
        || match expected {
            "Node" => true,
            "SourceFile" => actual == "SourceFile",
            "Statement" => is_statement_type_name(actual),
            "Declaration" => is_declaration_type_name(actual),
            "IterationStatement" => is_iteration_type_name(actual),
            "Expression" => is_expression_type_name(actual),
            "Literal" => is_literal_type_name(actual),
            "TypeNode" => is_type_node_type_name(actual),
            "Pattern" => is_pattern_type_name(actual),
            "BindingPattern" => matches!(actual, "IdentifierPattern" | "ArrayPattern"),
            "ClassMember" => is_class_member_type_name(actual),
            "InterfaceMember" => is_interface_member_type_name(actual),
            "Parameter" | "Identifier" | "Annotation" | "TypeParameter" => actual == expected,
            _ => false,
        }
}

fn type_name_alias_matches(actual: &str, expected: &str) -> bool {
    matches!(
        (expected, actual),
        ("NumericLiteral" | "IntLiteral", "IntLiteral")
            | ("IdentifierExpression", "Identifier")
            | ("ArrayLiteralExpression" | "ArrayExpression", "ArrayLiteral")
            | ("TemplateExpression", "TemplateLiteral")
            | ("TypeofType", "TypeQuery")
            | ("NamedType", "TypeReference")
            | ("ArrowFunctionType", "FunctionType")
            | ("ArrayTypeNode", "ArrayType")
            | ("TupleTypeNode", "TupleType")
            | ("ArrowExpression", "ArrowFunctionExpression")
            | ("VariableDeclaration", "VariableStatement")
    )
}

fn is_statement_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "Statement"
            | "ImportDeclaration"
            | "ExportDeclaration"
            | "ExportDefaultDeclaration"
            | "FunctionDeclaration"
            | "ClassDeclaration"
            | "EnumDeclaration"
            | "InterfaceDeclaration"
            | "TypeDeclaration"
            | "TypeStatement"
            | "NamespaceDeclaration"
            | "AnnotationDeclaration"
            | "MacroDeclaration"
            | "DeclareGlobalDeclaration"
            | "VariableStatement"
            | "BlockStatement"
            | "ReturnStatement"
            | "IfStatement"
            | "WhileStatement"
            | "DoWhileStatement"
            | "ForStatement"
            | "ForInStatement"
            | "ForOfStatement"
            | "BreakStatement"
            | "ContinueStatement"
            | "TryStatement"
            | "ExpressionStatement"
    )
}

fn is_iteration_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "WhileStatement"
            | "DoWhileStatement"
            | "ForStatement"
            | "ForInStatement"
            | "ForOfStatement"
    )
}

fn is_declaration_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "ImportDeclaration"
            | "ExportDeclaration"
            | "ExportDefaultDeclaration"
            | "FunctionDeclaration"
            | "ClassDeclaration"
            | "EnumDeclaration"
            | "InterfaceDeclaration"
            | "TypeDeclaration"
            | "NamespaceDeclaration"
            | "AnnotationDeclaration"
            | "MacroDeclaration"
            | "DeclareGlobalDeclaration"
    )
}

fn is_expression_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "Expression"
            | "Identifier"
            | "IntLiteral"
            | "RegExpLiteral"
            | "FloatLiteral"
            | "StringLiteral"
            | "BooleanLiteral"
            | "NullLiteral"
            | "UndefinedLiteral"
            | "ThisExpression"
            | "SuperExpression"
            | "ArrayLiteral"
            | "SpreadExpression"
            | "ParenthesizedExpression"
            | "UnaryExpression"
            | "UpdateExpression"
            | "BinaryExpression"
            | "InstanceOfExpression"
            | "ConditionalExpression"
            | "AssignmentExpression"
            | "CallExpression"
            | "MemberExpression"
            | "IndexExpression"
            | "AwaitExpression"
            | "YieldExpression"
            | "ArrowFunctionExpression"
            | "GeneratorFunctionExpression"
            | "ImportExpression"
            | "AsExpression"
            | "MatchExpression"
            | "TemplateLiteral"
            | "QuoteExpression"
            | "Annotation"
    )
}

fn is_literal_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "IntLiteral"
            | "RegExpLiteral"
            | "FloatLiteral"
            | "StringLiteral"
            | "BooleanLiteral"
            | "NullLiteral"
            | "UndefinedLiteral"
    )
}

fn is_pattern_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "Pattern"
            | "BindingPattern"
            | "IdentifierPattern"
            | "TypePattern"
            | "OrPattern"
            | "ArrayPattern"
            | "EnumPattern"
            | "WildcardPattern"
            | "LiteralPattern"
            | "FloatConstantPattern"
    )
}

fn is_type_node_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "TypeNode"
            | "TypeReference"
            | "UnionType"
            | "IntersectionType"
            | "ArrayType"
            | "TupleType"
            | "LiteralType"
            | "KeywordType"
            | "TypeQuery"
            | "ConditionalType"
            | "TypeMatch"
            | "InferType"
            | "ParenthesizedType"
            | "IndexedAccessType"
    )
}

fn is_class_member_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "ClassMember"
            | "ClassMethodDeclaration"
            | "ClassFieldDeclaration"
            | "ClassGetterDeclaration"
            | "ClassSetterDeclaration"
            | "ClassConstructorDeclaration"
            | "StaticBlockDeclaration"
    )
}

fn is_interface_member_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "InterfaceMember"
            | "InterfaceFieldDeclaration"
            | "InterfaceMethodDeclaration"
            | "InterfaceGetterDeclaration"
            | "InterfaceSetterDeclaration"
            | "InterfaceCallSignature"
            | "InterfaceConstructSignature"
    )
}

fn annotation_type_name(type_node: &TypeNode) -> Option<&str> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.as_str()),
        TypeNodeKind::Qualified { name, .. } => name.segments.last().map(|name| name.name.as_str()),
        _ => None,
    }
}

fn type_node_display_name(type_node: &TypeNode) -> String {
    annotation_type_name(type_node).unwrap_or("AST").to_owned()
}

fn macro_value_to_statements(value: MacroValue, span: Span) -> MacroResult<Vec<Statement>> {
    match value {
        MacroValue::Void | MacroValue::Undefined => Ok(Vec::new()),
        MacroValue::Node(MacroNode::Statement(statement)) => Ok(vec![*statement]),
        MacroValue::Node(MacroNode::Import(import)) => Ok(vec![Statement {
            span: import.span,
            kind: StatementKind::Import(*import),
        }]),
        MacroValue::Array(values) => {
            let mut statements = Vec::with_capacity(values.len());
            for value in values {
                match value {
                    MacroValue::Node(MacroNode::Statement(statement)) => {
                        statements.push(*statement);
                    }
                    MacroValue::Node(MacroNode::Import(import)) => {
                        statements.push(Statement {
                            span: import.span,
                            kind: StatementKind::Import(*import),
                        });
                    }
                    other => {
                        return Err(MacroError::new(
                            span,
                            "macro-return-type",
                            format!(
                                "a macro statement sequence cannot contain {}",
                                other.type_description()
                            ),
                        ));
                    }
                }
            }
            Ok(statements)
        }
        other => Err(MacroError::new(
            span,
            "macro-return-type",
            format!(
                "a macro targeting a declaration cannot return {}",
                other.type_description()
            ),
        )),
    }
}

fn macro_value_to_class_members(value: MacroValue, span: Span) -> MacroResult<Vec<ClassMember>> {
    match value {
        MacroValue::Void | MacroValue::Undefined => Ok(Vec::new()),
        MacroValue::Node(MacroNode::ClassMember(member)) => Ok(vec![member]),
        MacroValue::Array(values) => {
            let mut members = Vec::with_capacity(values.len());
            for value in values {
                match value {
                    MacroValue::Node(MacroNode::ClassMember(member)) => members.push(member),
                    other => {
                        return Err(MacroError::new(
                            span,
                            "macro-return-type",
                            format!(
                                "a macro class-member sequence cannot contain {}",
                                other.type_description()
                            ),
                        ));
                    }
                }
            }
            Ok(members)
        }
        other => Err(MacroError::new(
            span,
            "macro-return-type",
            format!(
                "a macro targeting a class member cannot return {}",
                other.type_description()
            ),
        )),
    }
}

fn macro_value_to_interface_members(
    value: MacroValue,
    span: Span,
) -> MacroResult<Vec<InterfaceMember>> {
    match value {
        MacroValue::Void | MacroValue::Undefined => Ok(Vec::new()),
        MacroValue::Node(MacroNode::InterfaceMember(member)) => Ok(vec![member]),
        MacroValue::Array(values) => {
            let mut members = Vec::with_capacity(values.len());
            for value in values {
                match value {
                    MacroValue::Node(MacroNode::InterfaceMember(member)) => members.push(member),
                    other => {
                        return Err(MacroError::new(
                            span,
                            "macro-return-type",
                            format!(
                                "a macro interface-member sequence cannot contain {}",
                                other.type_description()
                            ),
                        ));
                    }
                }
            }
            Ok(members)
        }
        other => Err(MacroError::new(
            span,
            "macro-return-type",
            format!(
                "a macro targeting an interface member cannot return {}",
                other.type_description()
            ),
        )),
    }
}

fn macro_value_to_parameters(value: MacroValue, span: Span) -> MacroResult<Vec<Parameter>> {
    match value {
        MacroValue::Void | MacroValue::Undefined => Ok(Vec::new()),
        MacroValue::Node(MacroNode::Parameter(parameter)) => Ok(vec![parameter]),
        MacroValue::Array(values) => {
            let mut parameters = Vec::with_capacity(values.len());
            for value in values {
                match value {
                    MacroValue::Node(MacroNode::Parameter(parameter)) => parameters.push(parameter),
                    other => {
                        return Err(MacroError::new(
                            span,
                            "macro-return-type",
                            format!(
                                "a macro parameter sequence cannot contain {}",
                                other.type_description()
                            ),
                        ));
                    }
                }
            }
            Ok(parameters)
        }
        other => Err(MacroError::new(
            span,
            "macro-return-type",
            format!(
                "a macro targeting a parameter cannot return {}",
                other.type_description()
            ),
        )),
    }
}

fn execute_macro(
    world: &World,
    calling_module: usize,
    reference: MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: MacroNode,
    state: &mut ExpansionState,
) -> MacroResult<(MacroValue, Option<MacroNode>)> {
    state.array_writes.release_cycles();
    if declaration.body.span.is_empty()
        && world.modules[reference.module]
            .source_file
            .is_ambient_span(declaration.span)
    {
        return Err(MacroError::new(
            annotation.span,
            "macro-implementation-missing",
            format!(
                "macro `{}` has no implementation and cannot be invoked",
                declaration.name.name
            ),
        ));
    }
    let target = MacroValue::Node(target);
    validate_macro_target(
        world,
        reference.module,
        declaration,
        &target,
        annotation.span,
    )?;
    let mutation_start = state.array_mutations.borrow().len();
    let mut evaluator = Evaluator::new(
        world,
        calling_module,
        calling_module,
        annotation.span,
        state,
    );
    evaluator.bind_macro_parameters(reference.module, declaration, annotation, target)?;
    let first_binding = declaration
        .parameters
        .first()
        .and_then(|parameter| parameter.pattern.as_identifier())
        .map(|identifier| identifier.name.clone());
    let flow = evaluator.execute_block(&declaration.body)?;
    let mut value = match flow {
        Flow::MatchYield(_) => {
            return Err(MacroError::new(
                declaration.span,
                "macro-execution",
                "yield must belong to a match branch",
            ))
        }
        Flow::Return(value) => value,
        Flow::Break | Flow::Continue => {
            return Err(MacroError::new(
                declaration.span,
                "macro-execution",
                "macro bodies cannot break or continue outside a loop",
            ))
        }
        Flow::None => MacroValue::Void,
    };
    if declaration.is_async {
        value = settle_promise_value(value, annotation.span)?;
    }
    let mut retained = if matches!(value, MacroValue::Void | MacroValue::Undefined) {
        first_binding.and_then(|name| match evaluator.lookup(&name) {
            Some(Some(MacroValue::Node(updated))) => Some(updated.clone()),
            _ => None,
        })
    } else {
        None
    };
    let mut mutations = evaluator
        .state
        .array_mutations
        .borrow_mut()
        .split_off(mutation_start);
    if let MacroValue::Node(node) = &mut value {
        apply_array_mutations_to_node(node, &mut mutations);
    }
    if let Some(node) = &mut retained {
        apply_array_mutations_to_node(node, &mut mutations);
    }
    Ok((value, retained))
}

fn macro_rejection_message(value: &MacroValue) -> String {
    match value {
        MacroValue::String(text) => text.clone(),
        MacroValue::UnpairedString(text) => text
            .to_utf8()
            .unwrap_or_else(|_| "unpaired string".to_owned()),
        MacroValue::Opaque(text) => text.clone(),
        other => other.type_description().to_owned(),
    }
}

fn settle_promise_value(value: MacroValue, span: Span) -> MacroResult<MacroValue> {
    match value {
        MacroValue::Promise(result) => match &*result {
            Ok(inner) => Ok(inner.clone()),
            Err(reason) => Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "macro Promise rejected: {}",
                    macro_rejection_message(reason)
                ),
            )),
        },
        other => Ok(other),
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
enum Flow {
    None,
    Return(MacroValue),
    MatchYield(MacroValue),
    Break,
    Continue,
}

// Keep the short circuit and the receiver of a method local to the postfix chain.
enum ChainResult<'e> {
    ShortCircuit,
    Value(MacroValue),
    Member(MacroValue, Cow<'e, str>, Span),
}

enum MacroPlace<'a> {
    Binding(&'a Identifier),
    Element(EvalArray<MacroValue>, usize),
    Property {
        parent: Box<MacroPlace<'a>>,
        property: String,
    },
}

enum CallTarget<'e> {
    Binding(ImportBinding),
    ContextMethod(Cow<'e, str>),
    SourceFileMethod(usize, Cow<'e, str>),
    TypeCheckerMethod(usize, Cow<'e, str>),
    NodeMethod(MacroNode, Cow<'e, str>),
    SemanticMethod(MacroValue, Cow<'e, str>),
    DiagnosticMethod(
        std::rc::Rc<std::cell::RefCell<MacroDiagnostic>>,
        Cow<'e, str>,
    ),
    ArrayMethod(EvalArray<MacroValue>, Cow<'e, str>),
    PrimitiveToString(MacroValue),
    PrimitiveMethod(MacroValue, Cow<'e, str>),
    Unsupported,
}

struct Evaluator<'a, 'b> {
    type_parameters: HashSet<String>,
    world: &'a World,
    module: usize,
    invocation_module: usize,
    scopes: Vec<HashMap<String, Option<MacroValue>>>,
    state: &'b mut ExpansionState,
    call_depth: usize,
    invocation_span: Span,
}

impl<'a, 'b> Evaluator<'a, 'b> {
    fn new(
        world: &'a World,
        module: usize,
        invocation_module: usize,
        invocation_span: Span,
        state: &'b mut ExpansionState,
    ) -> Self {
        Self {
            world,
            module,
            invocation_module,
            type_parameters: HashSet::new(),
            scopes: vec![HashMap::new()],
            state,
            call_depth: 0,
            invocation_span,
        }
    }

    fn push_block_scope(&mut self, block: &BlockStatement) {
        self.scopes.push(
            declared_value_bindings(&block.statements)
                .into_iter()
                .map(|name| (name, None))
                .collect(),
        );
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn bind(&mut self, name: String, value: MacroValue) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, Some(value));
        }
    }

    fn lookup(&self, name: &str) -> Option<&Option<MacroValue>> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    fn assign(&mut self, name: &str, value: MacroValue) -> MacroResult<()> {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(slot) = scope.get_mut(name) {
                if let Some(slot) = slot {
                    *slot = value;
                    return Ok(());
                }
                break;
            }
        }
        Err(MacroError::new(
            Span::empty(0),
            "macro-execution",
            format!("cannot assign to unknown macro binding `{name}`"),
        ))
    }

    fn resolve_place<'e>(&mut self, target: &'e Expression) -> MacroResult<MacroPlace<'e>> {
        match &target.kind {
            ExpressionKind::Parenthesized(inner) => self.resolve_place(inner),
            ExpressionKind::Identifier(id) => Ok(MacroPlace::Binding(id)),
            ExpressionKind::Member {
                object,
                property,
                optional: false,
            } => {
                let parent = self.resolve_place(object)?;
                Ok(MacroPlace::Property {
                    parent: Box::new(parent),
                    property: property.name.clone(),
                })
            }
            ExpressionKind::Index {
                object,
                index,
                optional: false,
            } => {
                let object = self.evaluate_expression(object)?;
                let index = macro_array_index(&self.evaluate_expression(index)?, target.span)?;
                match object {
                    MacroValue::Array(array) => Ok(MacroPlace::Element(array, index)),
                    other => Err(MacroError::new(
                        target.span,
                        "macro-execution",
                        format!("{} cannot be assigned by index", other.type_description()),
                    )),
                }
            }
            _ => Err(MacroError::new(
                target.span,
                "macro-unsupported",
                "macros can only assign to local identifiers and array indices",
            )),
        }
    }

    fn read_place_value(&self, place: &MacroPlace<'_>, span: Span) -> MacroResult<MacroValue> {
        match place {
            MacroPlace::Binding(id) => match self.lookup(&id.name) {
                Some(Some(value)) => Ok(value.clone()),
                Some(None) => Err(MacroError::new(
                    id.span,
                    "macro-execution",
                    format!("macro binding `{}` is uninitialized", id.name),
                )),
                None => Err(MacroError::new(
                    id.span,
                    "macro-execution",
                    format!("unknown macro value `{}`", id.name),
                )),
            },
            MacroPlace::Element(array, index) => {
                array.snapshot().get(*index).cloned().ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-execution",
                        format!("macro array index {index} is out of bounds"),
                    )
                })
            }
            MacroPlace::Property { parent, property } => {
                let object = self.read_place_value(parent, span)?;
                self.read_member(span, object, property)
            }
        }
    }

    fn write_place(
        &mut self,
        place: MacroPlace<'_>,
        value: MacroValue,
        span: Span,
    ) -> MacroResult<()> {
        match place {
            MacroPlace::Binding(id) => self.assign(&id.name, value),
            MacroPlace::Element(array, index) => self
                .state
                .array_writes
                .set(&array, index, value)
                .map_err(|message| MacroError::new(span, "macro-execution", message)),
            MacroPlace::Property { parent, property } => {
                let object = self.read_place_value(&parent, span)?;
                let updated = write_member_property(span, object, &property, value)?;
                self.write_place(*parent, updated, span)
            }
        }
    }

    fn bind_macro_parameters(
        &mut self,
        definition_module: usize,
        declaration: &MacroDeclaration,
        annotation: &Annotation,
        target: MacroValue,
    ) -> MacroResult<()> {
        let mut values = vec![target];
        for (index, argument) in annotation.arguments.iter().enumerate() {
            let parameter = declaration.parameters.get(index + 1);
            let node_syntax = parameter
                .and_then(|parameter| parameter.type_node.as_ref())
                .is_some_and(|type_node| {
                    self.parameter_accepts_node_syntax(definition_module, type_node)
                });
            let array_param = parameter
                .and_then(|parameter| parameter.type_node.as_ref())
                .is_some_and(|type_node| {
                    parameter_accepts_node_array_syntax(self.world, definition_module, type_node)
                });
            values.extend(self.annotation_argument_values(argument, node_syntax, array_param)?);
        }
        self.module = definition_module;
        self.bind_parameters(
            &declaration.parameters,
            &declaration.type_parameters,
            values,
            annotation.span,
            true,
        )
    }

    fn parameter_accepts_node_syntax(&self, module: usize, type_node: &TypeNode) -> bool {
        parameter_accepts_node_syntax(self.world, module, type_node)
    }

    fn annotation_node_expression(&self, expression: &Expression, array_param: bool) -> MacroValue {
        let node_expression = |expression: &Expression| {
            MacroValue::Node(MacroNode::Expression(Box::new(expression.clone())))
        };
        if array_param {
            if let ExpressionKind::ArrayLiteral(elements) = &expression.kind {
                let mut values = Vec::new();
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            values.push(node_expression(expression))
                        }
                        ArrayElement::Spread(spread) => {
                            values.push(node_expression(&spread.argument));
                        }
                        ArrayElement::Hole => values.push(MacroValue::Undefined),
                    }
                }
                return MacroValue::Array(values.into());
            }
        }
        node_expression(expression)
    }

    fn annotation_argument_values(
        &mut self,
        argument: &AnnotationArgument,
        node_syntax: bool,
        array_param: bool,
    ) -> MacroResult<Vec<MacroValue>> {
        match argument {
            AnnotationArgument::Expression(expression) if node_syntax => Ok(vec![
                self.annotation_node_expression(expression, array_param)
            ]),
            AnnotationArgument::Expression(expression) => {
                Ok(vec![self.evaluate_expression(expression)?])
            }
            AnnotationArgument::Type(type_node) => Ok(vec![MacroValue::Node(MacroNode::Type(
                Box::new(type_node.clone()),
            ))]),
            AnnotationArgument::Spread(spread) if node_syntax => {
                Ok(vec![self.annotation_node_expression(&spread.argument, true)])
            }
            AnnotationArgument::Spread(spread) => {
                match self.evaluate_expression(&spread.argument)? {
                    MacroValue::Array(values) => Ok(values.into_iter().collect()),
                    other => Err(MacroError::new(
                        spread.span,
                        "macro-argument-type",
                        format!(
                            "annotation spread arguments must be compile-time constant arrays, got {}",
                            other.type_description()
                        ),
                    )),
                }
            }
        }
    }

    fn bind_parameters(
        &mut self,
        parameters: &[Parameter],
        type_parameters: &[TypeParameter],
        values: Vec<MacroValue>,
        span: Span,
        from_macro_invocation: bool,
    ) -> MacroResult<()> {
        self.type_parameters
            .extend(type_parameters.iter().map(|p| p.name.name.clone()));
        let types =
            MacroParameterTypes::new(&self.world.modules[self.module].types, type_parameters);
        // All parameter names shadow outer bindings while their defaults run.
        let mut names = HashSet::new();
        for parameter in parameters {
            collect_binding_names(&parameter.pattern, &mut names);
        }
        self.scopes
            .push(names.into_iter().map(|name| (name, None)).collect());

        let mut arguments = values.into_iter();
        for (index, parameter) in parameters.iter().enumerate() {
            let label = || {
                parameter.pattern.as_identifier().map_or_else(
                    || format!("#{}", index + 1),
                    |identifier| format!("`{}`", identifier.name),
                )
            };
            let value = if parameter.is_rest {
                MacroValue::Array(arguments.by_ref().collect())
            } else {
                let value = arguments.next();
                if value.is_none() && !parameter.optional && parameter.default_value.is_none() {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("missing required macro argument {}", label()),
                    ));
                }
                self.binding_value(value, parameter.default_value.as_ref())?
            };
            if let Some(type_node) = &parameter.type_node {
                let optional_undefined =
                    parameter.optional && matches!(&value, MacroValue::Undefined);
                if !optional_undefined && !types.matches(&value, type_node) {
                    let expected = self.world.modules[self.module]
                        .types
                        .resolve(type_node)
                        .map_or_else(|| type_node_display_name(type_node), str::to_owned);
                    return Err(MacroError::new(
                        if from_macro_invocation {
                            span
                        } else {
                            parameter.span
                        },
                        "macro-argument-type",
                        format!(
                            "argument {} expects {expected}, got {}",
                            label(),
                            value.type_description()
                        ),
                    ));
                }
            }
            self.bind_parameter_pattern(&parameter.pattern, value)?;
        }
        if arguments.len() > 0 {
            return Err(MacroError::new(
                span,
                "macro-execution",
                format!("macro received {} extra argument(s)", arguments.len()),
            ));
        }
        Ok(())
    }

    fn binding_value(
        &mut self,
        value: Option<MacroValue>,
        default: Option<&Expression>,
    ) -> MacroResult<MacroValue> {
        match (value, default) {
            (Some(MacroValue::Undefined) | None, Some(default)) => {
                self.evaluate_expression(default)
            }
            (value, _) => Ok(value.unwrap_or(MacroValue::Undefined)),
        }
    }

    fn bind_parameter_pattern(
        &mut self,
        pattern: &BindingPattern,
        value: MacroValue,
    ) -> MacroResult<()> {
        match pattern {
            BindingPattern::Identifier(identifier) => self.bind(identifier.name.clone(), value),
            BindingPattern::Array(array) => {
                let MacroValue::Array(values) = value else {
                    return Err(MacroError::new(
                        array.span,
                        "macro-argument-type",
                        format!(
                            "array binding requires an array, got {}",
                            value.type_description()
                        ),
                    ));
                };
                let mut values = values.into_iter();
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Hole(_) => {
                            values.next();
                        }
                        ArrayBindingElement::Binding {
                            pattern,
                            default_value,
                            ..
                        } => {
                            let value =
                                self.binding_value(values.next(), default_value.as_ref())?;
                            self.bind_parameter_pattern(pattern, value)?;
                        }
                        ArrayBindingElement::Rest(rest) => {
                            return self.bind_parameter_pattern(
                                &rest.pattern,
                                MacroValue::Array(values.collect()),
                            );
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn execute_block(&mut self, block: &BlockStatement) -> MacroResult<Flow> {
        self.execute_block_with_tail(block, false)
    }

    fn execute_block_with_tail(
        &mut self,
        block: &BlockStatement,
        match_tail: bool,
    ) -> MacroResult<Flow> {
        self.push_block_scope(block);
        let result = (|| {
            for (index, statement) in block.statements.iter().enumerate() {
                if match_tail && index + 1 == block.statements.len() {
                    if let Some(tail) = crate::compile_time::match_tail_expression(statement) {
                        self.state.tick(statement.span)?;
                        return self.evaluate_expression(tail).map(Flow::MatchYield);
                    }
                }
                let flow = self.execute_statement(statement)?;
                if !matches!(flow, Flow::None) {
                    return Ok(flow);
                }
            }
            Ok(Flow::None)
        })();
        self.pop_scope();
        result
    }

    fn execute_statement(&mut self, statement: &Statement) -> MacroResult<Flow> {
        self.execute_statement_inner(statement)
            .or_else(|mut error| error.flow.take().map(|flow| *flow).ok_or(error))
    }

    fn execute_statement_inner(&mut self, statement: &Statement) -> MacroResult<Flow> {
        self.state.tick(statement.span)?;
        match &statement.kind {
            StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    let value = match &declaration.initializer {
                        Some(initializer) => self.evaluate_expression(initializer)?,
                        None => MacroValue::Undefined,
                    };
                    self.bind_parameter_pattern(&declaration.pattern, value)?;
                }
                Ok(Flow::None)
            }
            StatementKind::Return(return_statement) => {
                let value = match &return_statement.argument {
                    Some(argument) => self.evaluate_expression(argument)?,
                    None => MacroValue::Void,
                };
                Ok(Flow::Return(value))
            }
            StatementKind::If(if_statement) => {
                if truthy(&self.evaluate_expression(&if_statement.condition)?) {
                    self.execute_statement(&if_statement.then_branch)
                } else if let Some(else_branch) = &if_statement.else_branch {
                    self.execute_statement(else_branch)
                } else {
                    Ok(Flow::None)
                }
            }
            StatementKind::Block(block) => self.execute_block(block),
            StatementKind::Expression(expression) => {
                match &crate::compile_time::strip_parenthesized(&expression.expression).kind {
                    ExpressionKind::Yield(value) => {
                        return self.evaluate_match_yield(value).map(Flow::MatchYield)
                    }
                    ExpressionKind::Match(arm) => {
                        self.evaluate_match(arm.span, arm)?;
                    }
                    _ => {
                        self.evaluate_expression(&expression.expression)?;
                    }
                }
                Ok(Flow::None)
            }
            StatementKind::While(while_statement) => {
                while truthy(&self.evaluate_expression(&while_statement.condition)?) {
                    self.state.tick(while_statement.span)?;
                    match self.execute_statement(&while_statement.body)? {
                        Flow::None | Flow::Continue => {}
                        Flow::Break => break,
                        flow => return Ok(flow),
                    }
                }
                Ok(Flow::None)
            }
            StatementKind::DoWhile(do_while) => {
                loop {
                    self.state.tick(do_while.span)?;
                    match self.execute_statement(&do_while.body)? {
                        Flow::None | Flow::Continue => {}
                        Flow::Break => break,
                        flow => return Ok(flow),
                    }
                    if !truthy(&self.evaluate_expression(&do_while.condition)?) {
                        break;
                    }
                }
                Ok(Flow::None)
            }
            StatementKind::For(for_statement) => {
                self.scopes.push(HashMap::new());
                let result = self.execute_for(for_statement);
                self.pop_scope();
                result
            }
            StatementKind::ForIn(loop_) => {
                let source = self.evaluate_expression(&loop_.expression)?;
                let keys =
                    crate::compile_time::iteration_keys(source.as_array(), source.string_units())
                        .ok_or_else(|| {
                        MacroError::new(
                            loop_.expression.span,
                            "macro-execution",
                            "macro for-in requires an array or String",
                        )
                    })?;
                self.execute_for_each(
                    &loop_.binding,
                    &loop_.body,
                    loop_.span,
                    keys.map(MacroValue::String),
                )
            }
            StatementKind::ForOf(loop_) if !loop_.is_await => {
                let source = self.evaluate_expression(&loop_.expression)?;
                let elements = crate::evaluation::iteration_values(
                    source.as_array(),
                    source.string_units(),
                    MacroValue::from_utf16_string,
                )
                .ok_or_else(|| {
                    MacroError::new(
                        loop_.expression.span,
                        "macro-execution",
                        "macro for-of requires an array or String",
                    )
                })?;
                self.execute_for_each(&loop_.binding, &loop_.body, loop_.span, elements)
            }
            StatementKind::Break(_) => Ok(Flow::Break),
            StatementKind::Continue(_) => Ok(Flow::Continue),
            StatementKind::Empty => Ok(Flow::None),
            _ => Err(MacroError::new(
                statement.span,
                "macro-unsupported",
                format!(
                    "{} is not supported in the synchronous macro interpreter",
                    statement_kind_name(&statement.kind)
                ),
            )),
        }
    }

    fn execute_for_each(
        &mut self,
        binding: &ForEachBinding,
        body: &Statement,
        span: Span,
        elements: impl Iterator<Item = MacroValue>,
    ) -> MacroResult<Flow> {
        for value in elements {
            self.state.tick(span)?;
            self.scopes.push(HashMap::new());
            let result = (|| {
                match binding {
                    ForEachBinding::Variable(declaration) => {
                        self.bind_parameter_pattern(&declaration.declarations[0].pattern, value)?
                    }
                    ForEachBinding::Expression(target) => {
                        let place = self.resolve_place(target)?;
                        self.write_place(place, value, target.span)?;
                    }
                }
                self.execute_statement(body)
            })();
            self.pop_scope();
            match result? {
                Flow::Break => break,
                Flow::None | Flow::Continue => {}
                flow => return Ok(flow),
            }
        }
        Ok(Flow::None)
    }

    fn execute_for(&mut self, for_statement: &ForStatement) -> MacroResult<Flow> {
        match &for_statement.initializer {
            Some(ForInitializer::Variable(variable)) => {
                self.execute_statement(&Statement {
                    span: variable.span,
                    kind: StatementKind::Variable(variable.clone()),
                })?;
            }
            Some(ForInitializer::Expression(expression)) => {
                self.evaluate_expression(expression)?;
            }
            None => {}
        }
        loop {
            self.state.tick(for_statement.span)?;
            if let Some(condition) = &for_statement.condition {
                if !truthy(&self.evaluate_expression(condition)?) {
                    break;
                }
            }
            match self.execute_statement(&for_statement.body)? {
                Flow::None | Flow::Continue => {}
                Flow::Break => break,
                flow => return Ok(flow),
            }
            if let Some(update) = &for_statement.update {
                self.evaluate_expression(update)?;
            }
        }
        Ok(Flow::None)
    }

    fn evaluate_expression(&mut self, expression: &Expression) -> MacroResult<MacroValue> {
        let result = self.evaluate_chain(expression)?;
        let value = self.chain_value(result)?;
        Ok(value)
    }

    fn chain_value(&self, result: ChainResult<'_>) -> MacroResult<MacroValue> {
        match result {
            ChainResult::ShortCircuit => Ok(MacroValue::Undefined),
            ChainResult::Value(value) => Ok(value),
            ChainResult::Member(object, name, span) => self.read_member(span, object, &name),
        }
    }

    fn chain_receiver(
        &mut self,
        object: &Expression,
        optional: bool,
    ) -> MacroResult<Option<MacroValue>> {
        let result = self.evaluate_chain(object)?;
        if matches!(result, ChainResult::ShortCircuit) {
            return Ok(None);
        }
        let value = self.chain_value(result)?;
        if optional && matches!(value, MacroValue::Null | MacroValue::Undefined) {
            Ok(None)
        } else {
            Ok(Some(value))
        }
    }

    fn evaluate_chain<'e>(&mut self, expression: &'e Expression) -> MacroResult<ChainResult<'e>> {
        self.state.tick(expression.span)?;
        match self.resolve_expression_binding(expression) {
            Some(ImportBinding::PreludeClass(name)) => {
                return Ok(ChainResult::Value(MacroValue::PreludeClass(name)));
            }
            Some(ImportBinding::Builtin(builtin)) => {
                return Ok(ChainResult::Value(MacroValue::Opaque(format!(
                    "builtin:{builtin:?}"
                ))));
            }
            Some(ImportBinding::StdEnum(name)) => {
                return Ok(ChainResult::Value(MacroValue::Opaque(format!(
                    "enum:{name}"
                ))));
            }
            Some(ImportBinding::StdNamespace(source)) => {
                return Ok(ChainResult::Value(MacroValue::Opaque(format!(
                    "stdns:{source}"
                ))));
            }
            _ => {}
        }
        match &expression.kind {
            ExpressionKind::Parenthesized(inner) => match self.evaluate_chain(inner)? {
                ChainResult::ShortCircuit => Ok(ChainResult::Value(MacroValue::Undefined)),
                result => Ok(result),
            },
            ExpressionKind::Member {
                object,
                property,
                optional,
            } => {
                let Some(receiver) = self.chain_receiver(object, *optional)? else {
                    return Ok(ChainResult::ShortCircuit);
                };
                Ok(ChainResult::Member(
                    receiver,
                    property.name.as_str().into(),
                    property.span,
                ))
            }
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                let Some(receiver) = self.chain_receiver(object, *optional)? else {
                    return Ok(ChainResult::ShortCircuit);
                };
                let key = self.evaluate_expression(index)?;
                if matches!(
                    receiver,
                    MacroValue::Context | MacroValue::SourceFile(_) | MacroValue::TypeChecker(_)
                ) {
                    if let MacroValue::String(name) = key {
                        return Ok(ChainResult::Member(receiver, name.into(), expression.span));
                    }
                }
                self.read_index(expression.span, receiver, key)
                    .map(ChainResult::Value)
            }
            ExpressionKind::Call {
                callee,
                arguments,
                optional,
                ..
            } => self.evaluate_call(expression.span, callee, arguments, *optional),
            ExpressionKind::Await(inner) => {
                let value = self.evaluate_expression(inner)?;
                Ok(ChainResult::Value(settle_promise_value(
                    value,
                    expression.span,
                )?))
            }
            _ => self
                .evaluate_plain_expression(expression)
                .map(ChainResult::Value),
        }
    }

    fn evaluate_plain_expression(&mut self, expression: &Expression) -> MacroResult<MacroValue> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                if let Some(value) = identifier
                    .quote_origin
                    .is_none()
                    .then(|| self.lookup(&identifier.name))
                    .flatten()
                {
                    return value.clone().ok_or_else(|| {
                        MacroError::new(
                            identifier.span,
                            "macro-execution",
                            format!("macro binding `{}` is uninitialized", identifier.name),
                        )
                    });
                }
                if identifier.name == "Ordering" {
                    return Ok(MacroValue::Opaque("enum:Ordering".to_owned()));
                }
                Err(MacroError::new(
                    identifier.span,
                    "macro-execution",
                    format!("unknown macro value `{}`", identifier.name),
                ))
            }
            ExpressionKind::IntLiteral(value) => {
                let parsed = crate::annotations::parse_int_literal(value).ok_or_else(|| {
                    MacroError::new(
                        expression.span,
                        "macro-execution",
                        format!("invalid integer literal `{value}`"),
                    )
                })?;
                Ok(MacroValue::Int(parsed))
            }
            ExpressionKind::FloatLiteral(value) => {
                let parsed = crate::annotations::parse_float_literal(value)
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| {
                        MacroError::new(
                            expression.span,
                            "macro-execution",
                            format!("invalid float literal `{value}`"),
                        )
                    })?;
                Ok(MacroValue::Float(parsed))
            }
            ExpressionKind::StringLiteral(value) => Ok(MacroValue::String(value.value.clone())),
            ExpressionKind::BooleanLiteral(value) => Ok(MacroValue::Boolean(*value)),
            ExpressionKind::NullLiteral => Ok(MacroValue::Null),
            ExpressionKind::UndefinedLiteral => Ok(MacroValue::Undefined),
            ExpressionKind::ArrayLiteral(elements) => {
                let mut values = Vec::new();
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            values.push(self.evaluate_expression(expression)?);
                        }
                        ArrayElement::Spread(spread) => {
                            match self.evaluate_expression(&spread.argument)? {
                                MacroValue::Array(inner) => values.extend(inner),
                                other => {
                                    return Err(MacroError::new(
                                        spread.span,
                                        "macro-execution",
                                        format!(
                                            "cannot spread {} in a macro array",
                                            other.type_description()
                                        ),
                                    ));
                                }
                            }
                        }
                        ArrayElement::Hole => values.push(MacroValue::Undefined),
                    }
                }
                Ok(MacroValue::Array(values.into()))
            }
            ExpressionKind::Unary { operator, operand } => {
                let value = self.evaluate_expression(operand)?;
                match (operator, value) {
                    (UnaryOperator::Not, value) => Ok(MacroValue::Boolean(!truthy(&value))),
                    (UnaryOperator::Negate, MacroValue::Float(value)) => {
                        Ok(MacroValue::Float(-value))
                    }
                    (UnaryOperator::Negate, MacroValue::Int(value)) => {
                        value.checked_neg().map(MacroValue::Int).ok_or_else(|| {
                            MacroError::new(
                                expression.span,
                                "macro-execution",
                                "Int negation overflow",
                            )
                        })
                    }
                    (UnaryOperator::BitwiseNot, MacroValue::Int(value)) => {
                        Ok(MacroValue::Int(!value))
                    }
                    (UnaryOperator::Positive, MacroValue::Float(value)) => {
                        Ok(MacroValue::Float(value))
                    }
                    (operator, value) => Err(MacroError::new(
                        expression.span,
                        "macro-execution",
                        format!(
                            "operator {operator:?} cannot be applied to {} in a macro",
                            value.type_description()
                        ),
                    )),
                }
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                if *operator == BinaryOperator::LogicalAnd {
                    let left_value = self.evaluate_expression(left)?;
                    return if truthy(&left_value) {
                        self.evaluate_expression(right)
                    } else {
                        Ok(left_value)
                    };
                }
                if *operator == BinaryOperator::LogicalOr {
                    let left_value = self.evaluate_expression(left)?;
                    return if truthy(&left_value) {
                        Ok(left_value)
                    } else {
                        self.evaluate_expression(right)
                    };
                }
                if *operator == BinaryOperator::NullishCoalescing {
                    let left_value = self.evaluate_expression(left)?;
                    return if matches!(left_value, MacroValue::Null | MacroValue::Undefined) {
                        self.evaluate_expression(right)
                    } else {
                        Ok(left_value)
                    };
                }
                let left_value = self.evaluate_expression(left)?;
                let right_value = self.evaluate_expression(right)?;
                evaluate_binary(expression.span, *operator, left_value, right_value)
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                if truthy(&self.evaluate_expression(condition)?) {
                    self.evaluate_expression(when_true)
                } else {
                    self.evaluate_expression(when_false)
                }
            }
            ExpressionKind::Update {
                operator,
                prefix,
                operand,
            } => {
                let place = self.resolve_place(operand)?;
                let old_value = self.read_place_value(&place, expression.span)?;
                let new_value = match (operator, &old_value) {
                    (UpdateOperator::Increment, MacroValue::Float(value)) => {
                        MacroValue::Float(*value + 1.0)
                    }
                    (UpdateOperator::Decrement, MacroValue::Float(value)) => {
                        MacroValue::Float(*value - 1.0)
                    }
                    (UpdateOperator::Increment, MacroValue::Int(value)) => {
                        value.checked_add(1).map(MacroValue::Int).ok_or_else(|| {
                            MacroError::new(
                                expression.span,
                                "macro-execution",
                                "Int increment overflow",
                            )
                        })?
                    }
                    (UpdateOperator::Decrement, MacroValue::Int(value)) => {
                        value.checked_sub(1).map(MacroValue::Int).ok_or_else(|| {
                            MacroError::new(
                                expression.span,
                                "macro-execution",
                                "Int decrement overflow",
                            )
                        })?
                    }
                    (operator, value) => {
                        return Err(MacroError::new(
                            expression.span,
                            "macro-execution",
                            format!(
                                "operator {operator:?} cannot be applied to {} in a macro",
                                value.type_description()
                            ),
                        ));
                    }
                };
                self.write_place(place, new_value.clone(), operand.span)?;
                if *prefix {
                    Ok(new_value)
                } else {
                    Ok(old_value)
                }
            }
            ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                let place = self.resolve_place(target)?;
                match operator {
                    AssignmentOperator::Assign => {
                        let value = self.evaluate_expression(value)?;
                        self.write_place(place, value.clone(), target.span)?;
                        Ok(value)
                    }
                    AssignmentOperator::LogicalAndAssign
                    | AssignmentOperator::LogicalOrAssign
                    | AssignmentOperator::NullishAssign => {
                        let old_value = self.read_place_value(&place, target.span)?;
                        let short_circuit = match operator {
                            AssignmentOperator::LogicalAndAssign => !truthy(&old_value),
                            AssignmentOperator::LogicalOrAssign => truthy(&old_value),
                            AssignmentOperator::NullishAssign => {
                                !matches!(old_value, MacroValue::Null | MacroValue::Undefined)
                            }
                            _ => unreachable!(),
                        };
                        if short_circuit {
                            Ok(old_value)
                        } else {
                            let value = self.evaluate_expression(value)?;
                            self.write_place(place, value.clone(), target.span)?;
                            Ok(value)
                        }
                    }
                    _ => {
                        let old_value = self.read_place_value(&place, target.span)?;
                        let right = self.evaluate_expression(value)?;
                        let binary = match operator {
                            AssignmentOperator::AddAssign => BinaryOperator::Add,
                            AssignmentOperator::SubtractAssign => BinaryOperator::Subtract,
                            AssignmentOperator::MultiplyAssign => BinaryOperator::Multiply,
                            AssignmentOperator::DivideAssign => BinaryOperator::Divide,
                            AssignmentOperator::RemainderAssign => BinaryOperator::Remainder,
                            AssignmentOperator::ExponentAssign => BinaryOperator::Exponent,
                            AssignmentOperator::BitwiseAndAssign => BinaryOperator::BitwiseAnd,
                            AssignmentOperator::BitwiseOrAssign => BinaryOperator::BitwiseOr,
                            AssignmentOperator::BitwiseXorAssign => BinaryOperator::BitwiseXor,
                            AssignmentOperator::ShiftLeftAssign => BinaryOperator::ShiftLeft,
                            AssignmentOperator::ShiftRightAssign => BinaryOperator::ShiftRight,
                            AssignmentOperator::UnsignedShiftRightAssign => {
                                BinaryOperator::UnsignedShiftRight
                            }
                            _ => unreachable!(),
                        };
                        let new_value = evaluate_binary(expression.span, binary, old_value, right)?;
                        self.write_place(place, new_value.clone(), target.span)?;
                        Ok(new_value)
                    }
                }
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                let value = self.evaluate_expression(value)?;
                let name = match &type_node.kind {
                    TypeNodeKind::Named { name, .. } => name.name.clone(),
                    TypeNodeKind::Qualified { name, .. } => name
                        .segments
                        .iter()
                        .map(|s| s.name.clone())
                        .collect::<Vec<_>>()
                        .join("."),
                    _ => type_node_display_name(type_node),
                };
                let mut result =
                    matches!(&value, MacroValue::Node(node) if node_matches_type_name(node, &name));
                if let MacroValue::SemanticObject(object) = &value {
                    result = semantic_matches_type_name(object, &name);
                }
                if name == "Type" {
                    result = matches!(value, MacroValue::SemanticObject(_));
                }
                if matches!(&value, MacroValue::Node(_)) && is_ast_type_name(&name) {
                    result = result
                        || node_matches_type_name(
                            match &value {
                                MacroValue::Node(n) => n,
                                _ => unreachable!(),
                            },
                            &name,
                        );
                }
                if name == "Node" {
                    result = matches!(value, MacroValue::Node(_) | MacroValue::SourceFile(_));
                }
                if name == "Expression" {
                    result = matches!(
                        &value,
                        MacroValue::Node(MacroNode::Expression(_))
                            | MacroValue::Node(MacroNode::Identifier(_))
                    );
                }
                Ok(MacroValue::Boolean(result))
            }
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                let value = self.evaluate_expression(inner)?;
                crate::evaluation::checked_cast(
                    value,
                    type_node,
                    &self.world.modules[self.module].types,
                    |name| self.type_parameters.contains(name),
                )
                .map_err(|message| MacroError::new(expression.span, "macro-execution", message))
            }
            ExpressionKind::Template(template) => {
                let mut value = Utf16String::default();
                for (index, quasi) in template.quasis.iter().enumerate() {
                    push_cooked_utf16_quasi(&mut value, &quasi.raw);
                    if let Some(expression) = template.expressions.get(index) {
                        value.push_string(&macro_value_to_string(
                            &self.evaluate_expression(expression)?,
                            expression.span,
                        )?);
                    }
                }
                Ok(MacroValue::from_utf16_string(value))
            }
            ExpressionKind::Annotation(annotation) => {
                self.evaluate_diagnostic_annotation(annotation)
            }
            ExpressionKind::Match(match_expression) => self
                .evaluate_match(expression.span, match_expression)?
                .ok_or_else(|| {
                    MacroError::new(
                        expression.span,
                        "macro-execution",
                        "macro match arm must produce a value",
                    )
                }),
            ExpressionKind::Quote(quote) => self.evaluate_quote(quote),
            ExpressionKind::New {
                callee, arguments, ..
            } => {
                if let ExpressionKind::Identifier(identifier) = &callee.kind {
                    if identifier.name == "Error" || identifier.name == "MacroModuleError" {
                        let message = match arguments.first() {
                            Some(CallArgument::Expression(expression)) => {
                                let value = self.evaluate_expression(expression)?;
                                macro_value_to_string(&value, expression.span)?
                                    .to_utf8()
                                    .unwrap_or_default()
                            }
                            _ => String::new(),
                        };
                        return Ok(MacroValue::Opaque(format!("Error:{message}")));
                    }
                }
                Err(MacroError::new(
                    expression.span,
                    "macro-unsupported",
                    format!(
                        "{} is not supported in the synchronous macro interpreter",
                        expression_kind_name(&expression.kind)
                    ),
                ))
            }
            _ => Err(MacroError::new(
                expression.span,
                "macro-unsupported",
                format!(
                    "{} is not supported in the synchronous macro interpreter",
                    expression_kind_name(&expression.kind)
                ),
            )),
        }
    }

    fn evaluate_diagnostic_annotation(
        &mut self,
        annotation: &Annotation,
    ) -> MacroResult<MacroValue> {
        let name = annotation
            .name
            .segments
            .last()
            .map(|segment| segment.name.as_str())
            .unwrap_or_default();
        if name != "Diagnostic" {
            return Err(MacroError::new(
                annotation.span,
                "macro-argument-type",
                format!("nested annotation `{name}` cannot be used as a Diagnostic macro value"),
            ));
        }
        if annotation.arguments.is_empty() {
            return Err(MacroError::new(
                annotation.span,
                "macro-diagnostic",
                "`@Diagnostic` requires a String message and accepts an optional String code",
            ));
        }
        if annotation.arguments.len() > 2 {
            return Err(MacroError::new(
                annotation.span,
                "macro-diagnostic",
                "`@Diagnostic` accepts at most a message and a code",
            ));
        }
        let mut values = Vec::new();
        for argument in &annotation.arguments {
            let value = match argument {
                AnnotationArgument::Expression(expression) => {
                    self.evaluate_expression(expression)?
                }
                AnnotationArgument::Type(type_node) => {
                    return Err(MacroError::new(
                        type_node.span,
                        "macro-diagnostic",
                        "`@Diagnostic` message and code must be String values",
                    ));
                }
                AnnotationArgument::Spread(spread) => {
                    return Err(MacroError::new(
                        spread.span,
                        "macro-diagnostic",
                        "`@Diagnostic` does not accept spread arguments",
                    ));
                }
            };
            values.push(value);
        }
        let message = values[0]
            .string_units()
            .map(Iterator::collect)
            .ok_or_else(|| {
                MacroError::new(
                    annotation.span,
                    "macro-diagnostic",
                    format!(
                        "`@Diagnostic` message must be a String, got {}",
                        values[0].type_description()
                    ),
                )
            })?;
        let code = values
            .get(1)
            .map(|value| {
                value.string_units().map(Iterator::collect).ok_or_else(|| {
                    MacroError::new(
                        annotation.span,
                        "macro-diagnostic",
                        format!(
                            "`@Diagnostic` code must be a String, got {}",
                            value.type_description()
                        ),
                    )
                })
            })
            .transpose()?;
        Ok(MacroValue::Diagnostic(std::rc::Rc::new(
            std::cell::RefCell::new(MacroDiagnostic {
                message,
                code,
                severity: 1,
                node: None,
            }),
        )))
    }

    fn resolve_expression_binding(&self, expression: &Expression) -> Option<ImportBinding> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                let name = &identifier.name;
                if let Some(origin) = identifier.quote_origin.as_deref() {
                    if origin.module == QuoteModule::Prelude {
                        return prelude_binding(name);
                    }
                    let index = self
                        .world
                        .quote_definition_module(origin, self.invocation_module)?;
                    let module = &self.world.modules[index];
                    return local_declaration_binding(index, module, name)
                        .or_else(|| module.imports.get(name).copied())
                        .or_else(|| prelude_binding(name));
                }
                if let Some(value) = self.lookup(name) {
                    return match value {
                        Some(MacroValue::PreludeClass(name)) => {
                            Some(ImportBinding::PreludeClass(name))
                        }
                        _ => None,
                    };
                }
                let module = &self.world.modules[self.module];
                local_declaration_binding(self.module, module, name)
                    .or_else(|| module.imports.get(name).copied())
                    .or_else(|| prelude_binding(name))
            }
            ExpressionKind::Parenthesized(inner) => self.resolve_expression_binding(inner),
            ExpressionKind::Member {
                object, property, ..
            } => self.resolve_namespace_member(object, &property.name),
            ExpressionKind::Index { object, index, .. } => {
                let ExpressionKind::StringLiteral(property) = &index.kind else {
                    return None;
                };
                self.resolve_namespace_member(object, &property.value)
            }
            _ => None,
        }
    }

    fn resolve_namespace_member(&self, object: &Expression, name: &str) -> Option<ImportBinding> {
        match self.resolve_expression_binding(object)? {
            ImportBinding::Namespace(target) => {
                self.world.modules[target].exports.get(name).copied()
            }
            ImportBinding::StdNamespace(source) => standard_export_binding(source, name),
            ImportBinding::Builtin(BuiltinFunction::AstFactory(node)) if name == "create" => {
                Some(ImportBinding::AstFactoryMethod(node))
            }
            _ => None,
        }
    }

    fn evaluate_arguments(&mut self, arguments: &[CallArgument]) -> MacroResult<Vec<MacroValue>> {
        let mut values = Vec::new();
        for argument in arguments {
            match argument {
                CallArgument::Expression(expression) => {
                    values.push(self.evaluate_expression(expression)?);
                }
                CallArgument::Spread(spread) => {
                    match self.evaluate_expression(&spread.argument)? {
                        MacroValue::Array(inner) => values.extend(inner),
                        other => {
                            return Err(MacroError::new(
                                spread.span,
                                "macro-execution",
                                format!(
                                    "cannot spread {} as macro call arguments",
                                    other.type_description()
                                ),
                            ));
                        }
                    }
                }
            }
        }
        Ok(values)
    }

    fn evaluate_call<'e>(
        &mut self,
        span: Span,
        callee: &'e Expression,
        arguments: &[CallArgument],
        optional: bool,
    ) -> MacroResult<ChainResult<'e>> {
        if let Some(method) = promise_static_method(callee) {
            let values = self.evaluate_arguments(arguments)?;
            let value = values.into_iter().next().unwrap_or(MacroValue::Undefined);
            let promise = if method == "resolve" {
                MacroValue::Promise(std::rc::Rc::new(Ok(value)))
            } else {
                MacroValue::Promise(std::rc::Rc::new(Err(value)))
            };
            return Ok(ChainResult::Value(promise));
        }
        let target = if let Some(binding) = self.resolve_expression_binding(callee) {
            CallTarget::Binding(binding)
        } else {
            match self.evaluate_chain(callee)? {
                ChainResult::ShortCircuit => return Ok(ChainResult::ShortCircuit),
                ChainResult::Member(MacroValue::Context, name, _) => {
                    CallTarget::ContextMethod(name)
                }
                ChainResult::Member(MacroValue::SourceFile(module), name, _) => {
                    CallTarget::SourceFileMethod(module, name)
                }
                ChainResult::Member(MacroValue::TypeChecker(module), name, _) => {
                    CallTarget::TypeCheckerMethod(module, name)
                }
                ChainResult::Member(MacroValue::Node(node), name, _) => {
                    CallTarget::NodeMethod(node, name)
                }
                ChainResult::Member(MacroValue::SemanticObject(value), name, _) => {
                    CallTarget::SemanticMethod(MacroValue::SemanticObject(value), name)
                }
                ChainResult::Member(MacroValue::Diagnostic(diagnostic), name, _) => {
                    CallTarget::DiagnosticMethod(diagnostic, name)
                }
                ChainResult::Member(MacroValue::Array(values), name, _) => {
                    CallTarget::ArrayMethod(values, name)
                }
                ChainResult::Member(
                    receiver @ (MacroValue::Float(_)
                    | MacroValue::Boolean(_)
                    | MacroValue::Int(_)
                    | MacroValue::String(_)
                    | MacroValue::UnpairedString(_)),
                    name,
                    _,
                ) if name.as_ref() == "toString" => CallTarget::PrimitiveToString(receiver),
                ChainResult::Member(
                    receiver @ (MacroValue::Float(_) | MacroValue::Int(_)),
                    name,
                    _,
                ) => CallTarget::PrimitiveMethod(receiver, name),
                result => match self.chain_value(result)? {
                    MacroValue::Null | MacroValue::Undefined if optional => {
                        return Ok(ChainResult::ShortCircuit);
                    }
                    MacroValue::PreludeClass(name) => {
                        CallTarget::Binding(ImportBinding::PreludeClass(name))
                    }
                    MacroValue::Opaque(text) => {
                        if text == "builtin:UseMacroContext" {
                            CallTarget::Binding(ImportBinding::Builtin(
                                BuiltinFunction::UseMacroContext,
                            ))
                        } else if let Some(factory) = text
                            .strip_prefix("astfactorymethod:")
                            .and_then(ast_factory_name)
                        {
                            CallTarget::Binding(ImportBinding::AstFactoryMethod(factory))
                        } else if let Some(factory) =
                            text.strip_prefix("astfactory:").and_then(ast_factory_name)
                        {
                            CallTarget::Binding(ImportBinding::Builtin(
                                BuiltinFunction::AstFactory(factory),
                            ))
                        } else {
                            CallTarget::Unsupported
                        }
                    }
                    _ => CallTarget::Unsupported,
                },
            }
        };

        if let CallTarget::ArrayMethod(values, name) = &target {
            return self
                .call_array_method(span, values.clone(), name, arguments)
                .map(ChainResult::Value);
        }
        let arguments = self.evaluate_arguments(arguments)?;
        match target {
            CallTarget::Binding(ImportBinding::Builtin(builtin)) => self.call_builtin(span, builtin, arguments),
            CallTarget::Binding(ImportBinding::AstFactoryMethod(node)) => self.call_ast_factory(span, node, arguments),
            CallTarget::Binding(ImportBinding::StdEnum(name)) => Err(MacroError::new(span, "macro-execution", format!("enum `{name}` is not callable"))),
            CallTarget::Binding(ImportBinding::PreludeClass(name)) => self.call_prelude_conversion(span, name, arguments),
            CallTarget::Binding(ImportBinding::Function(reference)) => {
                let function = &self.world.modules[reference.module].functions[reference.name];
                self.call_user_function(reference.module, function, arguments, span)
            }
            CallTarget::Binding(ImportBinding::Macro(_)) => Err(MacroError::new(
                span,
                "macro-unsupported",
                "macros are invoked with `@Name`, not as ordinary functions",
            )),
            CallTarget::ContextMethod(name) => self.call_context_method(span, &name, arguments),
            CallTarget::SourceFileMethod(module, name) => self.call_source_file_method(span, module, &name, arguments),
            CallTarget::TypeCheckerMethod(module, name) => self.call_type_checker_method(span, module, &name, arguments),
            CallTarget::NodeMethod(node, name) => {
                let method = name.to_string();
                let value = self.call_node_method(span, node, &method, arguments)?;
                if method.starts_with("set") {
                    if let ExpressionKind::Member { object, .. } = &callee.kind {
                        if let Ok(place) = self.resolve_place(object) {
                            self.write_place(place, value.clone(), span)?;
                        }
                    }
                }
                Ok(value)
            }
            CallTarget::SemanticMethod(value, name) => self.call_semantic_method(span, value, &name, arguments),
            CallTarget::DiagnosticMethod(diagnostic, name) => self.call_diagnostic_method(span, diagnostic, &name, arguments),
            CallTarget::ArrayMethod(_, _) => Err(MacroError::new(span, "macro-execution", "array method call could not be resolved")),
            CallTarget::PrimitiveToString(receiver) => {
                self.call_primitive_to_string(span, receiver, &arguments)
            }
            CallTarget::PrimitiveMethod(receiver, name) => {
                self.call_primitive_method(span, receiver, &name, &arguments)
            }
            CallTarget::Binding(_) | CallTarget::Unsupported => Err(MacroError::new(
                span,
                "macro-execution",
                "macro calls must target a supported Prelude conversion, a std/ast factory, useMacroContext(), a user function, or a MacroContext/TypeChecker/SourceFile method",
            )),
        }.map(ChainResult::Value)
    }

    fn call_builtin(
        &mut self,
        span: Span,
        builtin: BuiltinFunction,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match builtin {
            BuiltinFunction::AstFactory(node) => self.call_ast_factory(span, node, arguments),
            BuiltinFunction::UseMacroContext => {
                if arguments.is_empty() {
                    Ok(MacroValue::Context)
                } else {
                    Err(MacroError::new(
                        span,
                        "macro-execution",
                        "`useMacroContext` does not accept arguments",
                    ))
                }
            }
        }
    }

    fn call_ast_factory(
        &mut self,
        span: Span,
        node: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        if node == "Diagnostic" {
            let message = arguments
                .first()
                .and_then(|value| value.string_units())
                .map(|units| units.collect())
                .ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-argument-type",
                        "Diagnostic.create requires a String message",
                    )
                })?;
            let severity = arguments.get(1).map(enum_variant_number).unwrap_or(1);
            let code = match arguments.get(2) {
                None | Some(MacroValue::Undefined) => None,
                Some(value) => Some(
                    value
                        .string_units()
                        .map(|units| units.collect())
                        .ok_or_else(|| {
                            MacroError::new(
                                span,
                                "macro-argument-type",
                                "Diagnostic.create code must be a String",
                            )
                        })?,
                ),
            };
            let diagnostic_node = arguments.get(3).cloned().and_then(|value| match value {
                MacroValue::Node(node) => Some(node),
                _ => None,
            });
            return Ok(MacroValue::Diagnostic(std::rc::Rc::new(
                std::cell::RefCell::new(MacroDiagnostic {
                    message,
                    code,
                    severity,
                    node: diagnostic_node,
                }),
            )));
        }
        if node == "InferType" {
            let Some(MacroValue::Node(MacroNode::Identifier(name))) = arguments.first() else {
                return Err(MacroError::new(
                    span,
                    "macro-argument-type",
                    "InferType.create requires an identifier argument",
                ));
            };
            let constraint = match arguments.get(1) {
                Some(MacroValue::Node(MacroNode::Type(type_node))) => {
                    Some(Box::new((**type_node).clone()))
                }
                _ => None,
            };
            return Ok(MacroValue::Node(MacroNode::Type(Box::new(TypeNode {
                span,
                kind: TypeNodeKind::Infer {
                    name: name.clone(),
                    constraint,
                },
            }))));
        }
        if node == "Identifier" {
            let Some(value) = arguments.first() else {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    "Identifier.create requires a name argument",
                ));
            };
            let mut identifier = identifier_from_value(value, span)?;
            if arguments.get(1).is_some_and(truthy) {
                identifier.name = format!(
                    "{}__hygiene{}",
                    identifier.name,
                    self.state.next_hygiene_id()
                );
            }
            return Ok(MacroValue::Node(MacroNode::Identifier(identifier)));
        }
        let source = synthesize_ast_factory_source(node, &arguments, span)?;
        let category = ast_factory_category(node);
        let parsed = crate::ast_parse_api::parse_ast_node(&source, category, span, |diagnostic| {
            if !self.state.diagnostics.contains(&diagnostic) {
                self.state.diagnostics.push(diagnostic);
            }
        });
        parsed.map(MacroValue::Node).ok_or_else(|| {
            MacroError::new(
                span,
                "macro-execution",
                format!("`{node}.create` could not build a node from `{source}`"),
            )
        })
    }

    fn call_prelude_conversion(
        &self,
        span: Span,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "String" => Ok(MacroValue::from_utf16_string(
                arguments
                    .first()
                    .map(|value| macro_value_to_string(value, span))
                    .transpose()?
                    .unwrap_or_default(),
            )),
            "Int" => {
                let value = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
                let number = match value {
                    MacroValue::Int(value) => value,
                    MacroValue::Float(value) if value.is_finite() && value.fract() == 0.0 => {
                        value.to_i64().ok_or_else(|| {
                            MacroError::new(span, "macro-execution", "`Int` conversion overflowed")
                        })?
                    }
                    MacroValue::String(value) => value.parse::<i64>().map_err(|_| {
                        MacroError::new(
                            span,
                            "macro-execution",
                            format!("`Int({value:?})` is not a valid macro integer"),
                        )
                    })?,
                    MacroValue::Boolean(value) => {
                        if value {
                            1
                        } else {
                            0
                        }
                    }
                    _ => {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "`Int` cannot convert this macro value",
                        ));
                    }
                };
                Ok(MacroValue::Int(number))
            }
            "Float" => {
                let value = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
                let number = match value {
                    MacroValue::Float(value) => value,
                    MacroValue::Int(value) => value as f64,
                    MacroValue::String(value) => value.parse::<f64>().map_err(|_| {
                        MacroError::new(
                            span,
                            "macro-execution",
                            format!("`Float({value:?})` is not a valid macro float"),
                        )
                    })?,
                    _ => {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "`Float` cannot convert this macro value",
                        ));
                    }
                };
                Ok(MacroValue::Float(number))
            }
            "Boolean" => Ok(MacroValue::Boolean(arguments.first().is_some_and(truthy))),
            "Error" => {
                let message = arguments
                    .first()
                    .map(|value| macro_value_to_string(value, span))
                    .transpose()?
                    .and_then(|text| text.to_utf8().ok())
                    .unwrap_or_default();
                Ok(MacroValue::Opaque(format!("Error:{message}")))
            }
            _ => Err(MacroError::new(
                span,
                "macro-unsupported",
                format!("calling the Prelude class `{name}` is unsupported in macro execution"),
            )),
        }
    }

    fn call_array_method(
        &mut self,
        span: Span,
        values: EvalArray<MacroValue>,
        name: &str,
        arguments: &[CallArgument],
    ) -> MacroResult<MacroValue> {
        let evaluated = |this: &mut Self| this.evaluate_arguments(arguments);
        match name {
            "push" => {
                let items = evaluated(self)?;
                let mut len = values.len();
                for item in items {
                    values
                        .push(item)
                        .map_err(|message| MacroError::new(span, "macro-execution", message))?;
                    len += 1;
                }
                Ok(MacroValue::Int(len as i64))
            }
            "pop" => values
                .pop()
                .map(|value| value.unwrap_or(MacroValue::Undefined))
                .map_err(|message| MacroError::new(span, "macro-execution", message)),
            "shift" => values
                .shift()
                .map(|value| value.unwrap_or(MacroValue::Undefined))
                .map_err(|message| MacroError::new(span, "macro-execution", message)),
            "unshift" => {
                let items = evaluated(self)?;
                values
                    .unshift(items)
                    .map(|len| MacroValue::Int(len as i64))
                    .map_err(|message| MacroError::new(span, "macro-execution", message))
            }
            "join" | "toString" => {
                let separator = match arguments.first() {
                    Some(CallArgument::Expression(expression)) => {
                        let value = self.evaluate_expression(expression)?;
                        macro_value_to_string(&value, span)?
                            .to_utf8()
                            .unwrap_or_default()
                    }
                    _ => ",".to_owned(),
                };
                let mut parts = Vec::new();
                for value in values.snapshot().iter() {
                    parts.push(
                        macro_value_to_string(value, span)?
                            .to_utf8()
                            .unwrap_or_default(),
                    );
                }
                Ok(MacroValue::String(parts.join(&separator)))
            }
            "slice" => {
                let args = evaluated(self)?;
                let snapshot = values.snapshot();
                let len = snapshot.len() as i64;
                let normalize = |value: i64| {
                    if value < 0 {
                        (len + value).max(0)
                    } else {
                        value.min(len)
                    }
                };
                let start = match args.first() {
                    Some(MacroValue::Int(value)) => normalize(*value),
                    Some(MacroValue::Float(value)) => normalize(*value as i64),
                    _ => 0,
                };
                let end = match args.get(1) {
                    Some(MacroValue::Int(value)) => normalize(*value),
                    Some(MacroValue::Float(value)) => normalize(*value as i64),
                    _ => len,
                };
                let mut result = Vec::new();
                if start < end {
                    result.extend(snapshot[start as usize..end as usize].iter().cloned());
                }
                Ok(MacroValue::Array(result.into()))
            }
            "concat" => {
                let args = evaluated(self)?;
                let mut result: Vec<MacroValue> = values.snapshot().iter().cloned().collect();
                for arg in args {
                    match arg {
                        MacroValue::Array(items) => result.extend(items.snapshot().iter().cloned()),
                        other => result.push(other),
                    }
                }
                Ok(MacroValue::Array(result.into()))
            }
            "includes" | "indexOf" => {
                let args = evaluated(self)?;
                let needle = args.first().cloned().unwrap_or(MacroValue::Undefined);
                let start = match args.get(1) {
                    Some(MacroValue::Int(value)) => (*value).max(0) as usize,
                    Some(MacroValue::Float(value)) => (*value as i64).max(0) as usize,
                    _ => 0,
                };
                let found = values
                    .snapshot()
                    .iter()
                    .enumerate()
                    .skip(start)
                    .find(|(_, item)| macro_values_equal(item, &needle))
                    .map(|(index, _)| index);
                if name == "includes" {
                    Ok(MacroValue::Boolean(found.is_some()))
                } else {
                    Ok(MacroValue::Int(found.map_or(-1, |index| index as i64)))
                }
            }
            "at" => {
                let args = evaluated(self)?;
                let snapshot = values.snapshot();
                let index = match args.first() {
                    Some(MacroValue::Int(value)) => {
                        let index = *value;
                        if index < 0 {
                            snapshot.len() as i64 + index
                        } else {
                            index
                        }
                    }
                    Some(MacroValue::Float(value)) => {
                        let index = *value as i64;
                        if index < 0 {
                            snapshot.len() as i64 + index
                        } else {
                            index
                        }
                    }
                    _ => 0,
                };
                if index < 0 || index as usize >= snapshot.len() {
                    Ok(MacroValue::Undefined)
                } else {
                    Ok(snapshot[index as usize].clone())
                }
            }
            "reverse" => {
                let mut snapshot: Vec<MacroValue> = values.snapshot().iter().cloned().collect();
                snapshot.reverse();
                values
                    .replace_elements(snapshot)
                    .map_err(|message| MacroError::new(span, "macro-execution", message))?;
                Ok(MacroValue::Array(values))
            }
            "map" | "filter" | "forEach" | "some" | "every" | "find" | "findIndex" => {
                let callback = arguments.first().ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-execution",
                        format!("Array.{name} requires a callback argument"),
                    )
                })?;
                let snapshot = values.snapshot();
                let mut mapped = Vec::new();
                let mut found = None;
                for (index, value) in snapshot.iter().cloned().enumerate() {
                    self.state.tick(span)?;
                    let result = self.invoke_callback_argument(
                        callback,
                        vec![
                            value.clone(),
                            MacroValue::Int(index as i64),
                            MacroValue::Array(values.clone()),
                        ],
                        span,
                    )?;
                    match name {
                        "map" => mapped.push(result),
                        "filter" => {
                            if truthy(&result) {
                                mapped.push(value);
                            }
                        }
                        "forEach" => {}
                        "some" => {
                            if truthy(&result) {
                                found = Some(MacroValue::Boolean(true));
                                break;
                            }
                        }
                        "every" => {
                            if !truthy(&result) {
                                found = Some(MacroValue::Boolean(false));
                                break;
                            }
                        }
                        "find" => {
                            if truthy(&result) {
                                found = Some(value);
                                break;
                            }
                        }
                        "findIndex" => {
                            if truthy(&result) {
                                found = Some(MacroValue::Int(index as i64));
                                break;
                            }
                        }
                        _ => unreachable!(),
                    }
                }
                Ok(match name {
                    "map" | "filter" => MacroValue::Array(mapped.into()),
                    "forEach" => MacroValue::Undefined,
                    "some" => found.unwrap_or(MacroValue::Boolean(false)),
                    "every" => found.unwrap_or(MacroValue::Boolean(true)),
                    "find" => found.unwrap_or(MacroValue::Undefined),
                    "findIndex" => found.unwrap_or(MacroValue::Int(-1)),
                    _ => unreachable!(),
                })
            }
            "reduce" => {
                let callback = arguments.first().ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-execution",
                        "Array.reduce requires a callback argument",
                    )
                })?;
                let snapshot = values.snapshot();
                let (mut accumulator, start) = match arguments.get(1) {
                    Some(CallArgument::Expression(expression)) => {
                        (self.evaluate_expression(expression)?, 0)
                    }
                    Some(CallArgument::Spread(spread)) => {
                        let value = self.evaluate_expression(&spread.argument)?;
                        (value, 0)
                    }
                    None => {
                        let Some(first) = snapshot.first().cloned() else {
                            return Err(MacroError::new(
                                span,
                                "macro-execution",
                                "Array.reduce of an empty array requires an initial value",
                            ));
                        };
                        (first, 1)
                    }
                };
                for (index, value) in snapshot.iter().cloned().enumerate().skip(start) {
                    self.state.tick(span)?;
                    accumulator = self.invoke_callback_argument(
                        callback,
                        vec![
                            accumulator,
                            value,
                            MacroValue::Int(index as i64),
                            MacroValue::Array(values.clone()),
                        ],
                        span,
                    )?;
                }
                Ok(accumulator)
            }
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown array method {}", name),
            )),
        }
    }

    fn call_primitive_to_string(
        &self,
        span: Span,
        receiver: MacroValue,
        arguments: &[MacroValue],
    ) -> MacroResult<MacroValue> {
        match receiver {
            MacroValue::String(value) => Ok(MacroValue::String(value)),
            MacroValue::UnpairedString(value) => Ok(MacroValue::UnpairedString(value)),
            MacroValue::Boolean(value) => Ok(MacroValue::String(value.to_string())),
            MacroValue::Int(value) => {
                let radix = primitive_to_string_radix(span, arguments)?;
                Ok(MacroValue::String(if radix == 10 {
                    value.to_string()
                } else {
                    let negative = value < 0;
                    let magnitude = value.unsigned_abs();
                    let mut digits = String::new();
                    let mut remaining = magnitude;
                    loop {
                        let digit = (remaining % u64::from(radix)) as u32;
                        digits.push(char::from_digit(digit, radix).unwrap());
                        remaining /= u64::from(radix);
                        if remaining == 0 {
                            break;
                        }
                    }
                    if negative {
                        digits.push('-');
                    }
                    digits.chars().rev().collect()
                }))
            }
            MacroValue::Float(value) => {
                let radix = primitive_to_string_radix(span, arguments)?;
                Ok(MacroValue::String(format_number_radix(value, radix)))
            }
            other => Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "{} does not support `toString` in macros",
                    other.type_description()
                ),
            )),
        }
    }

    fn call_primitive_method(
        &self,
        span: Span,
        receiver: MacroValue,
        name: &str,
        arguments: &[MacroValue],
    ) -> MacroResult<MacroValue> {
        match (receiver, name) {
            (MacroValue::Int(value), "toFloat") if arguments.is_empty() => {
                Ok(MacroValue::Float(value as f64))
            }
            (MacroValue::Float(value), "toInt") if arguments.is_empty() => {
                if !value.is_finite()
                    || value.trunc() < i64::MIN as f64
                    || value.trunc() > i64::MAX as f64
                {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "Float.toInt requires a finite value in the Int range",
                    ));
                }
                Ok(MacroValue::Int(value.trunc() as i64))
            }
            (MacroValue::Float(value), "isFinite") if arguments.is_empty() => {
                Ok(MacroValue::Boolean(value.is_finite()))
            }
            (MacroValue::Float(value), "isNaN") if arguments.is_empty() => {
                Ok(MacroValue::Boolean(value.is_nan()))
            }
            (MacroValue::Float(value), "isInteger") if arguments.is_empty() => Ok(
                MacroValue::Boolean(value.is_finite() && value.fract() == 0.0),
            ),
            (_, method) => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unsupported numeric method `{method}` in a macro"),
            )),
        }
    }

    fn invoke_callback_argument(
        &mut self,
        argument: &CallArgument,
        values: Vec<MacroValue>,
        span: Span,
    ) -> MacroResult<MacroValue> {
        let CallArgument::Expression(expression) = argument else {
            return Err(MacroError::new(
                span,
                "macro-execution",
                "array callbacks must be arrow functions, function expressions, or function references",
            ));
        };
        match &crate::compile_time::strip_parenthesized(expression).kind {
            ExpressionKind::Arrow(arrow) => self.invoke_arrow_callable(arrow, values, span),
            ExpressionKind::Function(function) => self.invoke_function_callable(function, values, span),
            ExpressionKind::Identifier(_) => {
                if let Some(ImportBinding::Function(reference)) =
                    self.resolve_expression_binding(expression)
                {
                    let function = &self.world.modules[reference.module].functions[reference.name];
                    self.call_user_function(reference.module, function, values, span)
                } else {
                    Err(MacroError::new(
                        span,
                        "macro-execution",
                        "array callback must reference a macro helper function",
                    ))
                }
            }
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                "array callbacks must be arrow functions, function expressions, or function references",
            )),
        }
    }

    fn bind_callback_parameters(
        &mut self,
        parameters: &[Parameter],
        values: Vec<MacroValue>,
    ) -> MacroResult<()> {
        self.scopes.push(HashMap::new());
        let mut values = values.into_iter();
        for parameter in parameters {
            if parameter.is_rest {
                let rest: Vec<MacroValue> = values.by_ref().collect();
                self.bind_parameter_pattern(&parameter.pattern, MacroValue::Array(rest.into()))?;
            } else {
                let value = self.binding_value(values.next(), parameter.default_value.as_ref())?;
                self.bind_parameter_pattern(&parameter.pattern, value)?;
            }
        }
        Ok(())
    }

    fn invoke_arrow_callable(
        &mut self,
        arrow: &ArrowFunctionExpression,
        values: Vec<MacroValue>,
        span: Span,
    ) -> MacroResult<MacroValue> {
        if self.call_depth >= MAX_MACRO_CALL_DEPTH {
            return Err(MacroError::new(
                arrow.span,
                "macro-recursion-limit",
                format!("macro function calls exceeded the depth limit of {MAX_MACRO_CALL_DEPTH}"),
            ));
        }
        let mut evaluator = Evaluator {
            world: self.world,
            module: self.module,
            invocation_module: self.invocation_module,
            type_parameters: self.type_parameters.clone(),
            scopes: vec![HashMap::new()],
            state: &mut *self.state,
            call_depth: self.call_depth + 1,
            invocation_span: self.invocation_span,
        };
        evaluator.bind_callback_parameters(&arrow.parameters, values)?;
        match &arrow.body {
            ArrowFunctionBody::Expression(expression) => evaluator.evaluate_expression(expression),
            ArrowFunctionBody::Block(block) => match evaluator.execute_block(block)? {
                Flow::Return(value) | Flow::MatchYield(value) => Ok(value),
                Flow::None => Ok(MacroValue::Undefined),
                Flow::Break | Flow::Continue => Err(MacroError::new(
                    span,
                    "macro-execution",
                    "array callback cannot break or continue outside a loop",
                )),
            },
        }
    }

    fn invoke_function_callable(
        &mut self,
        function: &FunctionExpression,
        values: Vec<MacroValue>,
        span: Span,
    ) -> MacroResult<MacroValue> {
        if function.is_async {
            return Err(MacroError::new(
                function.span,
                "macro-unsupported",
                "async functions cannot run in the synchronous macro interpreter",
            ));
        }
        if self.call_depth >= MAX_MACRO_CALL_DEPTH {
            return Err(MacroError::new(
                function.span,
                "macro-recursion-limit",
                format!("macro function calls exceeded the depth limit of {MAX_MACRO_CALL_DEPTH}"),
            ));
        }
        let mut evaluator = Evaluator {
            world: self.world,
            module: self.module,
            invocation_module: self.invocation_module,
            type_parameters: self.type_parameters.clone(),
            scopes: vec![HashMap::new()],
            state: &mut *self.state,
            call_depth: self.call_depth + 1,
            invocation_span: self.invocation_span,
        };
        evaluator.bind_callback_parameters(&function.parameters, values)?;
        match evaluator.execute_block(&function.body)? {
            Flow::Return(value) | Flow::MatchYield(value) => Ok(value),
            Flow::None => Ok(MacroValue::Undefined),
            Flow::Break | Flow::Continue => Err(MacroError::new(
                span,
                "macro-execution",
                "array callback cannot break or continue outside a loop",
            )),
        }
    }

    fn call_node_method(
        &mut self,
        span: Span,
        node: MacroNode,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "getSourcePosition" => {
                let s = node_span(&node);
                let line = 1 + self.world.modules.get(self.module).map_or(0, |m| {
                    m.source[..s.start.min(m.source.len())]
                        .matches('\n')
                        .count()
                });
                let column = 1 + self.world.modules.get(self.module).map_or(0, |m| {
                    m.source[..s.start.min(m.source.len())]
                        .rsplit('\n')
                        .next()
                        .unwrap_or("")
                        .len()
                });
                let data = SemanticTypeData {
                    value: Some(MacroValue::String(format!("{},{},{}", line, column, s.end))),
                    ..Default::default()
                };
                Ok(MacroValue::SemanticObject(std::rc::Rc::new(
                    SemanticTypeValue {
                        kind: "SourcePosition",
                        display: "SourcePosition".to_owned(),
                        data: std::rc::Rc::new(std::cell::RefCell::new(data)),
                    },
                )))
            }
            "clone" => Ok(MacroValue::Node(node)),
            "toString" => Ok(MacroValue::String(node_to_source(&node))),
            "getIdentifier" => Ok(node_identifier(&node)
                .map(|id| MacroValue::Node(MacroNode::Identifier(id)))
                .unwrap_or(MacroValue::Undefined)),
            "getExpression" | "getCondition" | "getCallee" | "getTarget" | "getBody"
            | "getValue" | "getReturnType" | "getType" | "getInitializer" | "getPattern"
            | "getMessage" | "getSeverity" | "getCode" | "getNode" | "getDeclaration"
            | "getMembers" | "getParameters" | "getArguments" | "getStatements"
            | "getAnnotations" | "getLeft" | "getRight" | "getFrom" | "getDefaultImport"
            | "getNamespaceImport" | "getLocal" | "getExported" | "getImported" | "getLabel"
            | "getFinally" | "getGuard" | "getThenBranch" | "getElseBranch" | "getConstraint"
            | "getDefault" | "getElementType" | "getTag" | "getQuasis" | "getInterpolations"
            | "getTypeArguments" | "getVariableKind" | "getAccessModifier" | "getBound"
            | "getSourcePath" | "getSourceText" | "getInterface" | "getBaseType"
            | "getBaseInterfaces" | "getInterfaces" | "getMember" => {
                read_node_method_value(&node, name, &arguments, span)
            }
            "setName" | "setMessage" | "setSeverity" | "setCode" | "setNode" | "setValue"
            | "setType" | "setTarget" | "setCallee" | "setFrom" | "setBody" | "setIdentifier"
            | "setVariableKind" | "setTypeArguments" | "setParameters" | "setArguments"
            | "setCondition" | "setThenBranch" | "setElseBranch" | "setInitializer"
            | "setExpression" | "setDefaultValue" | "setPattern" | "setReturnType"
            | "setAnnotations" | "setStatements" | "setMembers" => {
                mutate_node(&node, name, &arguments, span).map(MacroValue::Node)
            }
            "getName" => Ok(MacroValue::String(match &node {
                MacroNode::Identifier(id) => id.name.clone(),
                MacroNode::Statement(statement) => {
                    declaration_name(statement).unwrap_or_default().to_owned()
                }
                _ => String::new(),
            })),
            "getStart" | "getEnd" | "getLine" | "getColumn" => {
                let span = node_span(&node);
                let source = self
                    .world
                    .modules
                    .get(self.module)
                    .map_or("", |module| module.source.as_str());
                let start = span.start.min(source.len());
                match name {
                    "getStart" => Ok(MacroValue::Int(span.start as i64)),
                    "getEnd" => Ok(MacroValue::Int(span.end as i64)),
                    "getLine" => Ok(MacroValue::Int(
                        (1 + source[..start].matches('\n').count()) as i64,
                    )),
                    _ => Ok(MacroValue::Int(
                        (1 + source[..start].rsplit('\n').next().unwrap_or("").len()) as i64,
                    )),
                }
            }
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown AST node method `{name}`"),
            )),
        }
    }

    fn call_diagnostic_method(
        &mut self,
        span: Span,
        diagnostic: std::rc::Rc<std::cell::RefCell<MacroDiagnostic>>,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "getMessage" => {
                let text = diagnostic.borrow().message.clone();
                Ok(MacroValue::from_utf16_string(text))
            }
            "setMessage" => {
                let Some(MacroValue::String(text)) = arguments.first() else {
                    return Err(MacroError::new(
                        span,
                        "macro-argument-type",
                        "setMessage expects a String",
                    ));
                };
                diagnostic.borrow_mut().message = Utf16String::from(text.as_str());
                Ok(MacroValue::Diagnostic(diagnostic))
            }
            "getSeverity" => Ok(MacroValue::Int(diagnostic.borrow().severity as i64)),
            "setSeverity" => {
                diagnostic.borrow_mut().severity =
                    arguments.first().map(enum_variant_number).unwrap_or(1);
                Ok(MacroValue::Diagnostic(diagnostic))
            }
            "getCode" => Ok(diagnostic
                .borrow()
                .code
                .clone()
                .map(MacroValue::from_utf16_string)
                .unwrap_or(MacroValue::Undefined)),
            "setCode" => {
                let code = match arguments.first() {
                    Some(MacroValue::String(text)) => Some(Utf16String::from(text.as_str())),
                    _ => None,
                };
                diagnostic.borrow_mut().code = code;
                Ok(MacroValue::Diagnostic(diagnostic))
            }
            "getNode" => Ok(diagnostic
                .borrow()
                .node
                .clone()
                .map(MacroValue::Node)
                .unwrap_or(MacroValue::Undefined)),
            "setNode" => {
                let node = match arguments.first() {
                    Some(MacroValue::Node(node)) => Some(node.clone()),
                    _ => None,
                };
                diagnostic.borrow_mut().node = node;
                Ok(MacroValue::Diagnostic(diagnostic))
            }
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown Diagnostic method `{name}`"),
            )),
        }
    }

    fn call_semantic_method(
        &mut self,
        span: Span,
        value: MacroValue,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let MacroValue::SemanticObject(object) = value else {
            return Err(MacroError::new(
                span,
                "macro-execution",
                "expected a semantic Type",
            ));
        };
        let data = object.data.borrow().clone();
        match name {
            "toString" => Ok(MacroValue::String(object.display.clone())),
            "equals" => {
                let other = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
                Ok(MacroValue::Boolean(semantic_values_equal_values(
                    &MacroValue::SemanticObject(object.clone()),
                    &other,
                )))
            }
            "compareTo" => {
                let other = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
                let ordering = semantic_type_values_compare(
                    &MacroValue::SemanticObject(object.clone()),
                    &other,
                )
                .unwrap_or("Ordering.Unordered");
                Ok(MacroValue::Opaque(ordering.to_owned()))
            }
            "getName" => Ok(MacroValue::String(data.name.unwrap_or_default())),
            "getValue" => Ok(data.value.unwrap_or(MacroValue::Undefined)),
            "getDeclaration" => Ok(data
                .declaration
                .map(MacroValue::Node)
                .unwrap_or(MacroValue::Undefined)),
            "getMembers" => Ok(MacroValue::Array(
                data.members
                    .iter()
                    .map(|member| {
                        MacroValue::SemanticObject(std::rc::Rc::new(SemanticTypeValue {
                            kind: "Member",
                            display: member.name.clone(),
                            data: std::rc::Rc::new(std::cell::RefCell::new(SemanticTypeData {
                                name: Some(member.name.clone()),
                                value: Some(MacroValue::SemanticObject(member.ty.clone())),
                                is_static: member.is_static,
                                is_readonly_member: member.is_readonly,
                                is_optional: member.is_optional,
                                is_method: member.is_method,
                                access: member.access,
                                declaration: member.declaration.clone(),
                                ..Default::default()
                            })),
                        }))
                    })
                    .collect(),
            )),
            "getMember" => {
                let wanted = match arguments.first() {
                    Some(MacroValue::String(text)) => text.as_str(),
                    _ => "",
                };
                Ok(data
                    .members
                    .iter()
                    .find(|member| member.name == wanted)
                    .map(|member| {
                        MacroValue::SemanticObject(std::rc::Rc::new(SemanticTypeValue {
                            kind: "Member",
                            display: member.name.clone(),
                            data: std::rc::Rc::new(std::cell::RefCell::new(SemanticTypeData {
                                name: Some(member.name.clone()),
                                value: Some(MacroValue::SemanticObject(member.ty.clone())),
                                is_static: member.is_static,
                                is_readonly_member: member.is_readonly,
                                is_optional: member.is_optional,
                                is_method: member.is_method,
                                access: member.access,
                                declaration: member.declaration.clone(),
                                ..Default::default()
                            })),
                        }))
                    })
                    .unwrap_or(MacroValue::Undefined))
            }
            "getBaseType" | "getReturnType" | "getConstraint" => {
                let inner = if name == "getBaseType" {
                    data.base
                } else if name == "getReturnType" {
                    data.return_type
                } else {
                    data.constraint
                };
                Ok(inner
                    .map(MacroValue::SemanticObject)
                    .unwrap_or(MacroValue::Undefined))
            }
            "getInterfaces" | "getBaseInterfaces" => Ok(MacroValue::Array(
                data.interfaces
                    .into_iter()
                    .map(MacroValue::SemanticObject)
                    .collect(),
            )),
            "getType" => Ok(data.value.unwrap_or_else(|| {
                MacroValue::SemanticObject(std::rc::Rc::new(empty_semantic_type("unknown")))
            })),
            "getAccessModifier" => Ok(MacroValue::Int(data.access as i64)),
            "getStart" => Ok(MacroValue::Int(0)),
            "getLine" => match data.value {
                Some(MacroValue::String(text)) => Ok(MacroValue::Int(
                    text.split(',')
                        .next()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1),
                )),
                _ => Ok(MacroValue::Int(1)),
            },
            "getColumn" => match data.value {
                Some(MacroValue::String(text)) => Ok(MacroValue::Int(
                    text.split(',')
                        .nth(1)
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1),
                )),
                _ => Ok(MacroValue::Int(1)),
            },
            "getEnd" => match data.value {
                Some(MacroValue::String(text)) => Ok(MacroValue::Int(
                    text.split(',')
                        .nth(2)
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0),
                )),
                _ => Ok(MacroValue::Int(0)),
            },
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown Type method `{name}`"),
            )),
        }
    }

    fn call_context_method(
        &mut self,
        span: Span,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "report" => {
                let Some(diagnostic) = arguments.first() else {
                    return Err(MacroError::new(
                        self.invocation_span,
                        "macro-argument-type",
                        "`MacroContext.report` requires a Diagnostic argument",
                    ));
                };
                if arguments.len() > 1 {
                    return Err(MacroError::new(
                        self.invocation_span,
                        "macro-argument-type",
                        "`MacroContext.report` accepts exactly one diagnostic",
                    ));
                }
                let MacroValue::Diagnostic(diagnostic) = diagnostic else {
                    return Err(MacroError::new(
                        self.invocation_span,
                        "macro-argument-type",
                        format!(
                            "`MacroContext.report` expects a Diagnostic, got {}",
                            diagnostic.type_description()
                        ),
                    ));
                };
                let diagnostic = diagnostic.borrow();
                let severity = macro_diagnostic_severity(diagnostic.severity);
                let message = diagnostic.message.to_utf8();
                let code = diagnostic
                    .code
                    .as_ref()
                    .map(Utf16String::to_utf8)
                    .transpose();
                let (Ok(message), Ok(code)) = (message, code) else {
                    return Err(unpaired_string_error(
                        self.invocation_span,
                        "`MacroContext.report`",
                    ));
                };
                let reported = Diagnostic::error_with_code(
                    self.invocation_span,
                    code.as_deref().unwrap_or("macro-reported"),
                    message,
                )
                .with_severity_value(severity);
                if !self.state.diagnostics.contains(&reported) {
                    self.state.diagnostics.push(reported);
                }
                Ok(MacroValue::Void)
            }
            "getTypeChecker" => {
                if !arguments.is_empty() {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "`MacroContext.getTypeChecker` does not accept arguments",
                    ));
                }
                Ok(MacroValue::TypeChecker(self.invocation_module))
            }
            "getSourceFile" => {
                if !arguments.is_empty() {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "`MacroContext.getSourceFile` does not accept arguments",
                    ));
                }
                Ok(MacroValue::SourceFile(self.invocation_module))
            }
            "getPlatformTarget" => Ok(MacroValue::Int(match self.state.target.platform {
                crate::Platform::Windows => 0,
                crate::Platform::MacOS => 1,
                crate::Platform::Linux => 2,
                crate::Platform::Android => 3,
                crate::Platform::IOS => 4,
                crate::Platform::HarmonyOS => 5,
                crate::Platform::OpenHarmony => 6,
                crate::Platform::FreeBSD => 7,
            })),
            "getArchitectureTarget" => Ok(MacroValue::Int(match self.state.target.architecture {
                crate::Architecture::X64 => 0,
                crate::Architecture::ARM64 => 1,
                crate::Architecture::X86 => 2,
                crate::Architecture::ARM => 3,
                crate::Architecture::RISCV64 => 4,
                crate::Architecture::WASM32 => 5,
                crate::Architecture::WASM64 => 6,
            })),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown MacroContext method `{name}`"),
            )),
        }
    }

    fn call_source_file_method(
        &mut self,
        span: Span,
        module: usize,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        if !arguments.is_empty() {
            return Err(MacroError::new(
                span,
                "macro-execution",
                format!("SourceFile method `{name}` does not accept arguments"),
            ));
        }
        let source_file = self
            .world
            .modules
            .get(module)
            .ok_or_else(|| MacroError::new(span, "macro-execution", "unknown SourceFile"))?;
        match name {
            "getPath" | "getSourcePath" => Ok(MacroValue::String(source_file.source_path())),
            "getText" | "getSourceText" => Ok(MacroValue::String(source_file.source.clone())),
            "getStatements" => Ok(MacroValue::Array(
                source_file
                    .source_file
                    .statements
                    .iter()
                    .cloned()
                    .map(|statement| MacroValue::Node(MacroNode::Statement(Box::new(statement))))
                    .collect(),
            )),
            "getStart" | "getEnd" | "getLine" | "getColumn" => Ok(MacroValue::Int(0)),
            "getStatementCount" => Ok(MacroValue::Float(
                source_file.source_file.statements.len() as f64
            )),
            "getAstSummary" => Ok(MacroValue::String(module_ast_summary(source_file))),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown SourceFile method `{name}`"),
            )),
        }
    }

    fn call_type_checker_method(
        &mut self,
        span: Span,
        module: usize,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let require_one = |arguments: &[MacroValue]| -> MacroResult<MacroValue> {
            if arguments.len() != 1 {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!("TypeChecker.{} accepts exactly one argument", name),
                ));
            }
            Ok(arguments[0].clone())
        };
        match name {
            "typeOf" => {
                let value = require_one(&arguments)?;
                let hierarchy = semantic_hierarchy_for(self.world, module);
                let result = match value {
                    MacroValue::Node(node) => match &node {
                        MacroNode::Expression(expression) => {
                            semantic_type_for_expression(self.world, module, expression, &hierarchy)
                        }
                        MacroNode::Type(type_node) => {
                            semantic_type_for_type_node(self.world, module, type_node, &hierarchy)
                        }
                        MacroNode::Statement(statement) => {
                            semantic_type_for_statement(self.world, module, statement, &hierarchy)
                        }
                        MacroNode::ClassMember(member) => match semantic_member_type_from_class(
                            self.world, module, member, &hierarchy,
                        ) {
                            Some((_, ty, ..)) => ty,
                            None => MacroValue::Undefined,
                        },
                        MacroNode::InterfaceMember(member) => {
                            match semantic_member_type_from_interface(
                                self.world, module, member, &hierarchy,
                            ) {
                                Some((_, ty, ..)) => ty,
                                None => MacroValue::Undefined,
                            }
                        }
                        MacroNode::Parameter(parameter) => {
                            parameter.type_node.as_ref().map_or_else(
                                || semantic_unknown_type(module, &hierarchy),
                                |ty| {
                                    semantic_type_for_type_node(self.world, module, ty, &hierarchy)
                                },
                            )
                        }
                        _ => MacroValue::Undefined,
                    },
                    _ => MacroValue::Undefined,
                };
                Ok(result)
            }
            "resolveDeclaration" => {
                let value = require_one(&arguments)?;
                let MacroValue::Node(node) = value else {
                    return Ok(MacroValue::Undefined);
                };
                let resolved = match &node {
                    MacroNode::Identifier(identifier) => {
                        semantic_resolve_declaration(self.world, module, &identifier.name)
                    }
                    MacroNode::Expression(expression) => match &expression.kind {
                        ExpressionKind::Identifier(identifier) => {
                            semantic_resolve_declaration(self.world, module, &identifier.name)
                        }
                        _ => None,
                    },
                    MacroNode::Type(type_node) => {
                        let target_name = semantic_type_node_name(type_node);
                        let is_named = matches!(
                            type_node.kind,
                            TypeNodeKind::Named { .. } | TypeNodeKind::Qualified { .. }
                        );
                        if !is_named {
                            None
                        } else {
                            target_name.and_then(|name| {
                                semantic_resolve_declaration(self.world, module, &name)
                            })
                        }
                    }
                    _ => None,
                };
                Ok(resolved
                    .map(|(_, statement)| {
                        MacroValue::Node(MacroNode::Statement(Box::new(statement)))
                    })
                    .unwrap_or(MacroValue::Undefined))
            }
            "getImportedSourceFile" => {
                if arguments.is_empty() || arguments.len() > 2 {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "TypeChecker.getImportedSourceFile expects a module specifier and optional relative source file",
                    ));
                }
                let MacroValue::String(from) = arguments[0].clone() else {
                    return Ok(MacroValue::Undefined);
                };
                let origin = match arguments.get(1) {
                    None | Some(MacroValue::Undefined) => module,
                    Some(MacroValue::SourceFile(index)) => *index,
                    Some(_) => return Ok(MacroValue::Undefined),
                };
                if !semantic_static_import_exists(self.world, origin, &from) {
                    return Ok(MacroValue::Undefined);
                }
                let Some(target) = semantic_module_index(self.world, origin, &from) else {
                    return Ok(MacroValue::Undefined);
                };
                Ok(MacroValue::SourceFile(target))
            }
            "getAnnotations" => {
                let value = require_one(&arguments)?;
                let MacroValue::Node(node) = value else {
                    return Ok(MacroValue::Array(Vec::new().into()));
                };
                let annotations =
                    semantic_collect_annotations(self.world, module, &node, module, false);
                Ok(MacroValue::Array(
                    annotations
                        .into_iter()
                        .map(|annotation| MacroValue::Node(MacroNode::Annotation(annotation)))
                        .collect(),
                ))
            }
            "getTypeOfName" => {
                let Some(MacroValue::String(type_name)) = arguments.first() else {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "TypeChecker.getTypeOfName requires a String name",
                    ));
                };
                if arguments.len() > 1 {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "TypeChecker.getTypeOfName accepts exactly one argument",
                    ));
                }
                let hierarchy = semantic_hierarchy_for(self.world, module);
                let canonical = semantic_std_canonical(type_name);
                Ok(make_semantic_type(
                    "Type",
                    type_name.clone(),
                    canonical,
                    module,
                    &hierarchy,
                    SemanticTypeData {
                        name: Some(type_name.clone()),
                        ..Default::default()
                    },
                ))
            }
            "getProjectModuleCount" => {
                if !arguments.is_empty() {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "TypeChecker.getProjectModuleCount does not accept arguments",
                    ));
                }
                Ok(MacroValue::Float(self.world.modules.len() as f64))
            }
            "getProjectModulePaths" => {
                if !arguments.is_empty() {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "TypeChecker.getProjectModulePaths does not accept arguments",
                    ));
                }
                Ok(MacroValue::Array(
                    self.world
                        .modules
                        .iter()
                        .map(|module| MacroValue::String(module.source_path()))
                        .collect(),
                ))
            }
            "getSourceFile" => {
                if !arguments.is_empty() {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "TypeChecker.getSourceFile does not accept arguments",
                    ));
                }
                Ok(MacroValue::SourceFile(module))
            }
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown TypeChecker method {}", name),
            )),
        }
    }

    fn call_user_function(
        &mut self,
        function_module: usize,
        function: &FunctionDeclaration,
        arguments: Vec<MacroValue>,
        call_span: Span,
    ) -> MacroResult<MacroValue> {
        if function.is_async || function.is_generator {
            return Err(MacroError::new(
                function.span,
                "macro-unsupported",
                "async and generator functions cannot run in the synchronous macro interpreter",
            ));
        }
        if self.call_depth >= MAX_MACRO_CALL_DEPTH {
            return Err(MacroError::new(
                function.span,
                "macro-recursion-limit",
                format!("macro function calls exceeded the depth limit of {MAX_MACRO_CALL_DEPTH}"),
            ));
        }
        let mut evaluator = Evaluator {
            world: self.world,
            module: function_module,
            invocation_module: self.invocation_module,
            type_parameters: HashSet::new(),
            scopes: vec![HashMap::new()],
            state: &mut *self.state,
            call_depth: self.call_depth + 1,
            invocation_span: self.invocation_span,
        };
        evaluator.bind_parameters(
            &function.parameters,
            &function.type_parameters,
            arguments,
            call_span,
            false,
        )?;
        match evaluator.execute_block(&function.body)? {
            Flow::MatchYield(_) => Err(MacroError::new(
                function.span,
                "macro-execution",
                "yield must belong to a match branch",
            )),
            Flow::Return(value) => Ok(value),
            Flow::Break | Flow::Continue => Err(MacroError::new(
                function.span,
                "macro-execution",
                "macro helper functions cannot break or continue outside a loop",
            )),
            Flow::None => Ok(MacroValue::Undefined),
        }
    }

    fn read_member(&self, span: Span, object: MacroValue, name: &str) -> MacroResult<MacroValue> {
        if name == "length" {
            if let Some(units) = object.string_units() {
                return Ok(MacroValue::Int(units.count() as i64));
            }
        }
        match object {
            MacroValue::Array(values) if name == "length" => {
                Ok(MacroValue::Int(values.len() as i64))
            }
            MacroValue::Node(MacroNode::Identifier(identifier)) if name == "name" => {
                Ok(MacroValue::String(identifier.name))
            }
            MacroValue::Node(MacroNode::Statement(statement)) => {
                let value = read_statement_member(span, &statement, name)?;
                register_array_mutation(
                    &self.state.array_mutations,
                    &MacroNode::Statement(statement.clone()),
                    name,
                    &value,
                );
                Ok(value)
            }
            MacroValue::Node(MacroNode::Import(import)) if name == "source" => {
                Ok(MacroValue::String(import.source.value))
            }
            MacroValue::Node(MacroNode::ClassMember(member)) => {
                let value = read_class_member(span, &member, name)?;
                register_array_mutation(
                    &self.state.array_mutations,
                    &MacroNode::ClassMember(member.clone()),
                    name,
                    &value,
                );
                Ok(value)
            }
            MacroValue::Node(MacroNode::Type(type_node)) => {
                read_type_member(span, &type_node, name)
            }
            MacroValue::Node(MacroNode::Expression(expression)) => {
                let call_arguments = match &expression.kind {
                    ExpressionKind::Call { arguments, .. } => arguments
                        .iter()
                        .filter_map(|argument| match argument {
                            CallArgument::Expression(inner) => Some(MacroValue::Node(
                                MacroNode::Expression(Box::new(inner.clone())),
                            )),
                            _ => None,
                        })
                        .collect::<Vec<MacroValue>>(),
                    _ => Vec::new(),
                };
                let value = match name {
                    "arguments" => Ok(MacroValue::Array(EvalArray::from(call_arguments))),
                    other => Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("unknown AST node field `{other}`"),
                    )),
                }?;
                register_array_mutation(
                    &self.state.array_mutations,
                    &MacroNode::Expression(expression.clone()),
                    name,
                    &value,
                );
                Ok(value)
            }
            MacroValue::Node(MacroNode::Parameter(parameter)) if name == "type" => Ok(parameter
                .type_node
                .clone()
                .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
                .unwrap_or(MacroValue::Undefined)),
            MacroValue::Node(MacroNode::SourceFile(parsed)) => match name {
                "statementCount" => Ok(MacroValue::Float(parsed.statements.len() as f64)),
                "statements" => Ok(MacroValue::Array(
                    parsed
                        .statements
                        .iter()
                        .cloned()
                        .map(|statement| {
                            MacroValue::Node(MacroNode::Statement(Box::new(statement)))
                        })
                        .collect(),
                )),
                _ => Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!("parsed SourceFile does not expose macro field `{name}`"),
                )),
            },
            MacroValue::SourceFile(module) => {
                let source_file = self.world.modules.get(module).ok_or_else(|| {
                    MacroError::new(span, "macro-execution", "unknown SourceFile")
                })?;
                match name {
                    "path" => Ok(MacroValue::String(source_file.source_path())),
                    "text" => Ok(MacroValue::String(source_file.source.clone())),
                    "statementCount" => Ok(MacroValue::Float(
                        source_file.source_file.statements.len() as f64,
                    )),
                    "macroCount" => Ok(MacroValue::Float(source_file.macros.len() as f64)),
                    "functionCount" => Ok(MacroValue::Float(source_file.functions.len() as f64)),
                    "astSummary" => Ok(MacroValue::String(module_ast_summary(source_file))),
                    "statements" => Ok(MacroValue::Array(
                        source_file
                            .source_file
                            .statements
                            .iter()
                            .cloned()
                            .map(|statement| {
                                MacroValue::Node(MacroNode::Statement(Box::new(statement)))
                            })
                            .collect(),
                    )),
                    _ => Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("SourceFile does not expose macro field `{name}`"),
                    )),
                }
            }
            MacroValue::TypeChecker(_) => Err(MacroError::new(
                span,
                "macro-execution",
                format!("TypeChecker does not expose macro field `{name}`"),
            )),
            MacroValue::SemanticObject(object) => {
                let data = object.data.borrow();
                match name {
                    "kind" => Ok(MacroValue::String(object.kind.to_owned())),
                    "isAsync" => Ok(MacroValue::Boolean(data.is_async)),
                    "isTagged" => Ok(MacroValue::Boolean(data.is_tagged)),
                    "isReadonly" => Ok(MacroValue::Boolean(
                        data.is_readonly || data.is_readonly_member,
                    )),
                    "isStatic" => Ok(MacroValue::Boolean(data.is_static)),
                    "isOptional" => Ok(MacroValue::Boolean(data.is_optional)),
                    "isMethod" => Ok(MacroValue::Boolean(data.is_method)),
                    "parameters" => Ok(MacroValue::Array(
                        data.parameters
                            .iter()
                            .cloned()
                            .map(MacroValue::SemanticObject)
                            .collect(),
                    )),
                    "typeArguments" => Ok(MacroValue::Array(
                        data.type_arguments
                            .iter()
                            .cloned()
                            .map(MacroValue::SemanticObject)
                            .collect(),
                    )),
                    "members" => Ok(MacroValue::Array(
                        data.members
                            .iter()
                            .cloned()
                            .map(|m| MacroValue::String(m.name))
                            .collect(),
                    )),
                    "elements" => Ok(MacroValue::Array(
                        data.elements
                            .iter()
                            .cloned()
                            .map(MacroValue::SemanticObject)
                            .collect(),
                    )),
                    _ => Ok(MacroValue::Undefined),
                }
            }
            MacroValue::Diagnostic(diagnostic) => {
                let diagnostic = diagnostic.borrow();
                match name {
                    "severity" => Ok(MacroValue::Float(diagnostic.severity as f64)),
                    "message" => Ok(MacroValue::from_utf16_string(diagnostic.message.clone())),
                    "node" => Ok(diagnostic
                        .node
                        .clone()
                        .map(MacroValue::Node)
                        .unwrap_or(MacroValue::Undefined)),
                    "code" => Ok(diagnostic
                        .code
                        .clone()
                        .map(MacroValue::from_utf16_string)
                        .unwrap_or(MacroValue::Undefined)),
                    _ => Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("Diagnostic does not expose macro field `{name}`"),
                    )),
                }
            }
            MacroValue::Opaque(text) => {
                if let Some(enum_name) = text.strip_prefix("enum:") {
                    if let Some(value) = std_numeric_enum_member(enum_name, name) {
                        return Ok(MacroValue::Int(value));
                    }
                    return Ok(MacroValue::Opaque(format!("{enum_name}.{name}")));
                }
                if let Some(source) = text.strip_prefix("stdns:") {
                    if source == "std/ast" {
                        if name == "useMacroContext" {
                            return Ok(MacroValue::Opaque("builtin:UseMacroContext".to_owned()));
                        }
                        if let Some(factory) = ast_factory_name(name) {
                            return Ok(MacroValue::Opaque(format!("astfactory:{factory}")));
                        }
                        if AST_ENUM_NAMES.contains(&name) {
                            return Ok(MacroValue::Opaque(format!("enum:{name}")));
                        }
                        if let Some(factory) = ast_factory_name(name) {
                            return Ok(MacroValue::Opaque(format!("astfactory:{factory}")));
                        }
                    }
                    return Ok(MacroValue::Undefined);
                }
                if let Some(factory) = text.strip_prefix("astfactory:") {
                    if name == "create" {
                        return Ok(MacroValue::Opaque(format!("astfactorymethod:{factory}")));
                    }
                }
                if text.starts_with("astfactorymethod:") {
                    return Ok(MacroValue::Opaque(text));
                }
                Ok(MacroValue::Opaque(text))
            }
            other => Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "{} does not expose macro field `{name}`",
                    other.type_description()
                ),
            )),
        }
    }

    fn read_index(
        &self,
        span: Span,
        object: MacroValue,
        index: MacroValue,
    ) -> MacroResult<MacroValue> {
        if let Some(units) = object.string_units() {
            let index = match index {
                MacroValue::Int(index) => Some(index),
                _ => None,
            };
            return index_utf16_string(units, index)
                .map(MacroValue::from_utf16_string)
                .map_err(|message| MacroError::new(span, "macro-execution", message));
        }
        match (object, index) {
            (MacroValue::Array(values), key) => {
                let index = macro_array_index(&key, span)?;
                values.snapshot().get(index).cloned().ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-execution",
                        format!("array index {index} is out of bounds"),
                    )
                })
            }
            (other, _) => Err(MacroError::new(
                span,
                "macro-execution",
                format!("{} cannot be indexed in a macro", other.type_description()),
            )),
        }
    }

    fn evaluate_match_yield(&mut self, expression: &YieldExpression) -> MacroResult<MacroValue> {
        if expression.delegate {
            return Err(MacroError::new(
                expression.span,
                "macro-execution",
                "macro match cannot delegate yield",
            ));
        }
        match &expression.argument {
            Some(value) => self.evaluate_expression(value),
            None => Ok(MacroValue::Undefined),
        }
    }

    fn evaluate_match(
        &mut self,
        span: Span,
        match_expression: &MatchExpression,
    ) -> MacroResult<Option<MacroValue>> {
        let subject = self.evaluate_expression(&match_expression.subject)?;
        for arm in &match_expression.arms {
            self.scopes.push(HashMap::new());
            let result = (|| {
                if !self.pattern_matches(&arm.pattern, &subject)? {
                    return Ok(None);
                }
                if let Some(guard) = &arm.guard {
                    if !truthy(&self.evaluate_expression(guard)?) {
                        return Ok(None);
                    }
                }
                let value = match &arm.body {
                    MatchArmBody::Expression(expression) => Some(
                        match &crate::compile_time::strip_parenthesized(expression).kind {
                            ExpressionKind::Yield(value) => self.evaluate_match_yield(value)?,
                            _ => self.evaluate_expression(expression)?,
                        },
                    ),
                    MatchArmBody::Block(block) => {
                        match self.execute_block_with_tail(block, true)? {
                            Flow::MatchYield(value) => Some(value),
                            Flow::None => None,
                            flow => {
                                let mut error = MacroError::new(
                                    arm.span,
                                    "macro-execution",
                                    "match control flow escaped its statement",
                                );
                                error.flow = Some(Box::new(flow));
                                return Err(error);
                            }
                        }
                    }
                };
                Ok(Some(value))
            })();
            self.pop_scope();
            if let Some(value) = result? {
                return Ok(value);
            }
        }
        Err(MacroError::new(
            span,
            "macro-execution",
            "match expression had no matching arm during macro execution",
        ))
    }

    fn pattern_matches(&mut self, pattern: &Pattern, value: &MacroValue) -> MacroResult<bool> {
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Hole => Ok(true),
            PatternKind::Binding(identifier) => {
                self.bind(identifier.name.clone(), value.clone());
                Ok(true)
            }
            PatternKind::Literal(literal) => Ok(pattern_literal_matches(literal, value)),
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    if self.pattern_matches(pattern, value)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            PatternKind::Type { binding, .. } => {
                if let Some(binding) = binding {
                    self.bind(binding.name.clone(), value.clone());
                }
                Ok(true)
            }
            PatternKind::FloatConstant(identifier) => special_constant_matches(identifier, value),
            _ => Ok(false),
        }
    }

    fn evaluate_quote(&mut self, quote: &QuoteExpression) -> MacroResult<MacroValue> {
        let Some(node) = &quote.body.node else {
            return Err(MacroError::new(
                quote.span,
                "macro-quote",
                "quote expression does not contain parsed AST syntax",
            ));
        };
        let mut interpolations = Vec::new();
        for item in &quote.body.items {
            let QuoteItem::Interpolation(interpolation) = item else {
                continue;
            };
            let value = self.evaluate_expression(&interpolation.expression)?;
            interpolations.push(QuoteInterpolation {
                span: interpolation.span,
                is_spread: interpolation.is_spread,
                value: Some(value),
            });
        }
        let definition = &self.world.modules[self.module];
        let module = if self.module == self.invocation_module {
            QuoteModule::Local
        } else if let Some(path) = &definition.path {
            QuoteModule::Linked(path.clone())
        } else {
            QuoteModule::Unlinked(definition.specifier.clone())
        };
        let origin = Arc::new(QuoteOrigin {
            module,
            invocation: self.invocation_span,
        });
        let prelude = Arc::new(QuoteOrigin {
            module: QuoteModule::Prelude,
            invocation: self.invocation_span,
        });
        let compile_time = Arc::new(QuoteOrigin {
            module: QuoteModule::CompileTimeOnly,
            invocation: self.invocation_span,
        });
        let placeholders = interpolations
            .iter()
            .map(|interpolation| interpolation.span)
            .collect();
        let mut node = (**node).clone();
        let hygiene_id = self.state.next_hygiene_id();
        let mut mark = |identifier: &mut Identifier, value_reference: bool| {
            let name = &identifier.name;
            let origin = if value_reference
                && self
                    .scopes
                    .iter()
                    .rev()
                    .any(|scope| scope.contains_key(name))
            {
                &compile_time
            } else if origin.module != QuoteModule::Local
                && !definition.value_bindings.contains(name)
                && !definition.imports.contains_key(name)
                && !definition.types.named.contains_key(name)
                && !definition.types.aliases.contains_key(name)
            {
                &prelude
            } else {
                &origin
            };
            identifier.quote_origin = Some(origin.clone());
            self.state.quote_modules.insert(origin.module.clone());
        };
        let mut hygienizer = Hygienizer::new(Some(hygiene_id), placeholders, &mut mark);
        hygienizer.quote_node(&mut node, quote.category);
        if quote.category == QuoteCategory::ClassMember {
            if let QuoteNode::Expression(expression) = &mut node {
                if let ExpressionKind::Class(class) = &mut expression.kind {
                    if class.name.is_none() && class.members.len() == 1 {
                        let member = class.members.remove(0);
                        return substitute_class_member(member, &mut interpolations)
                            .map(|member| MacroValue::Node(MacroNode::ClassMember(member)));
                    }
                }
            }
        }
        if quote.category == QuoteCategory::InterfaceMember {
            if let QuoteNode::Statement(statement) = &mut node {
                if let StatementKind::Interface(interface) = &mut statement.kind {
                    if interface.members.len() == 1 {
                        let member = interface.members.remove(0);
                        let member = substitute_interface_member(member, &mut interpolations)?;
                        ensure_interpolations_consumed(&interpolations)?;
                        return Ok(MacroValue::Node(MacroNode::InterfaceMember(member)));
                    }
                }
            }
        }
        if quote.category == QuoteCategory::Parameter {
            if let QuoteNode::Statement(statement) = &mut node {
                if let StatementKind::Function(function) = &mut statement.kind {
                    if function.parameters.len() == 1 {
                        let parameter = function.parameters.remove(0);
                        let parameter = substitute_parameter(parameter, &mut interpolations)?;
                        ensure_interpolations_consumed(&interpolations)?;
                        return Ok(MacroValue::Node(MacroNode::Parameter(parameter)));
                    }
                }
            }
        }
        substitute_quote_node(node, &mut interpolations).map(MacroValue::Node)
    }
}

pub(crate) fn quoted_replacement(quote: &QuoteExpression) -> Option<&Expression> {
    let span = match (quote.category, quote.body.node.as_deref()?) {
        (
            QuoteCategory::Declaration | QuoteCategory::InterfaceMember | QuoteCategory::Parameter,
            QuoteNode::Statement(statement),
        ) => statement.span,
        (QuoteCategory::ClassMember, QuoteNode::Expression(expression)) => expression.span,
        _ => return None,
    };
    quote.body.items.iter().find_map(|item| match item {
        QuoteItem::Interpolation(part) if !part.is_spread && part.span == span => {
            Some(&part.expression)
        }
        _ => None,
    })
}

pub(crate) fn quoted_node_kind(quote: &QuoteExpression) -> Option<&'static str> {
    let node = quote.body.node.as_deref()?;
    Some(match (quote.category, node) {
        (QuoteCategory::ClassMember, QuoteNode::Expression(expression)) => {
            let ExpressionKind::Class(class) = &expression.kind else {
                return None;
            };
            class_member_kind_name(&class.members.first()?.kind)
        }
        (QuoteCategory::InterfaceMember, QuoteNode::Statement(statement)) => {
            let StatementKind::Interface(interface) = &statement.kind else {
                return None;
            };
            interface_member_kind_name(&interface.members.first()?.kind)
        }
        (QuoteCategory::Parameter, _) => "Parameter",
        (QuoteCategory::SourceFile, QuoteNode::SourceFile(_)) => "SourceFile",
        (_, QuoteNode::SourceFile(_)) => "SourceFileNode",
        (_, QuoteNode::Type(node)) => type_kind_name(&node.kind),
        (_, QuoteNode::Statement(node)) => statement_kind_name(&node.kind),
        (_, QuoteNode::Expression(node)) => expression_kind_name(&node.kind),
        (_, QuoteNode::Pattern(node)) => pattern_kind_name(&node.kind),
        (_, QuoteNode::Identifier(_)) => "Identifier",
        (_, QuoteNode::Annotation(_)) => "Annotation",
    })
}

pub(crate) fn visit_quote_references(
    source: &mut SourceFile,
    visit: &mut dyn FnMut(&mut Identifier),
) {
    let mut visit = |identifier: &mut Identifier, _| visit(identifier);
    Hygienizer::new(None, HashSet::new(), &mut visit).statement_list(&mut source.statements, true);
}

/// Value references outside a callable's lexical scopes, including defaults.
/// Keep static member paths so consumers can resolve namespace imports.
pub(crate) fn callable_value_references(
    parameters: &[Parameter],
    body: &BlockStatement,
) -> Vec<Vec<String>> {
    let mut references = Vec::new();
    let mut ignore = |_: &mut Identifier, _: bool| {};
    let mut walker = Hygienizer::new(None, HashSet::new(), &mut ignore);
    walker.free_values = Some(&mut references);
    walker.parameters(&mut parameters.to_vec(), true);
    walker.block(&mut body.clone());
    references
}

fn value_path(expression: &Expression) -> Option<Vec<String>> {
    let mut path = Vec::new();
    let mut current = expression;
    loop {
        match &current.kind {
            ExpressionKind::Identifier(id) => {
                path.push(id.name.clone());
                path.reverse();
                return Some(path);
            }
            ExpressionKind::Parenthesized(inner) => current = inner,
            ExpressionKind::Member {
                object, property, ..
            } => {
                path.push(property.name.clone());
                current = object;
            }
            ExpressionKind::Index { object, index, .. } => {
                let ExpressionKind::StringLiteral(key) = &index.kind else {
                    return None;
                };
                path.push(key.value.clone());
                current = object;
            }
            _ => return None,
        }
    }
}

#[derive(Default)]
struct QuoteLexicalScope {
    values: HashMap<String, String>,
    types: HashSet<String>,
    annotations: HashSet<String>,
}

struct Hygienizer<'a> {
    visit_annotation: Option<&'a mut dyn FnMut(&Annotation)>,
    free_values: Option<&'a mut Vec<Vec<String>>>,
    scopes: Vec<QuoteLexicalScope>,
    hygiene_id: Option<usize>,
    next_binding: usize,
    placeholders: HashSet<Span>,
    reference: &'a mut dyn FnMut(&mut Identifier, bool),
}

impl<'a> Hygienizer<'a> {
    fn new(
        hygiene_id: Option<usize>,
        placeholders: HashSet<Span>,
        reference: &'a mut dyn FnMut(&mut Identifier, bool),
    ) -> Self {
        Self {
            scopes: vec![QuoteLexicalScope::default()],
            free_values: None,
            visit_annotation: None,
            hygiene_id,
            next_binding: 0,
            placeholders,
            reference,
        }
    }

    fn quote_node(&mut self, node: &mut QuoteNode, category: QuoteCategory) {
        match node {
            QuoteNode::SourceFile(source) => self.statement_list(&mut source.statements, true),
            QuoteNode::Type(type_node) => self.type_node(type_node),
            QuoteNode::Statement(statement) if category == QuoteCategory::Parameter => {
                if let StatementKind::Function(function) = &mut statement.kind {
                    self.parameters(&mut function.parameters, true);
                }
            }
            QuoteNode::Statement(statement) => {
                self.statement_list(std::slice::from_mut(statement.as_mut()), true);
            }
            QuoteNode::Expression(expression) => self.expression(expression),
            QuoteNode::Pattern(pattern) => self.pattern(pattern),
            QuoteNode::Identifier(_) => {}
            QuoteNode::Annotation(annotation) => self.annotation(annotation),
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(QuoteLexicalScope::default());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn declare_value(&mut self, identifier: &Identifier, preserve: bool) {
        if self.hygiene_id.is_none() && self.free_values.is_none() {
            return;
        }
        if self.placeholders.contains(&identifier.span) {
            return;
        }
        let name = &identifier.name;
        let scope = self.scopes.last_mut().expect("quote scope");
        if scope.values.contains_key(name) {
            return;
        }
        let replacement = if let Some(hygiene_id) = self.hygiene_id.filter(|_| !preserve) {
            let replacement = format!("{name}__tsp_hygiene_{hygiene_id}_{}", self.next_binding);
            self.next_binding += 1;
            replacement
        } else {
            name.clone()
        };
        scope.values.insert(name.clone(), replacement);
    }

    fn declare_type(&mut self, identifier: &Identifier) {
        if self.hygiene_id.is_some() && !self.placeholders.contains(&identifier.span) {
            self.scopes
                .last_mut()
                .expect("quote scope")
                .types
                .insert(identifier.name.clone());
        }
    }

    fn declare_annotation(&mut self, identifier: &Identifier) {
        if !self.placeholders.contains(&identifier.span) {
            self.scopes
                .last_mut()
                .expect("quote scope")
                .annotations
                .insert(identifier.name.clone());
        }
    }

    fn rename_binding(&self, identifier: &mut Identifier) {
        if self.placeholders.contains(&identifier.span) {
            return;
        }
        if let Some(name) = self
            .scopes
            .last()
            .and_then(|scope| scope.values.get(&identifier.name))
        {
            identifier.name.clone_from(name);
        }
    }

    fn lookup(&self, name: &str) -> Option<&str> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.values.get(name).map(String::as_str))
    }

    fn identifier(&mut self, identifier: &mut Identifier) {
        if self.placeholders.contains(&identifier.span) {
            return;
        }
        if let Some(replacement) = self.lookup(&identifier.name) {
            identifier.name = replacement.to_owned();
        } else {
            (self.reference)(identifier, true);
        }
    }

    fn type_identifier(&mut self, identifier: &mut Identifier) {
        if identifier.name == "this" || self.placeholders.contains(&identifier.span) {
            return;
        }
        if !self
            .scopes
            .iter()
            .rev()
            .any(|scope| scope.types.contains(&identifier.name))
        {
            (self.reference)(identifier, false);
        }
    }

    fn declare_pattern(&mut self, pattern: &BindingPattern, preserve: bool) {
        match pattern {
            BindingPattern::Identifier(identifier) => self.declare_value(identifier, preserve),
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding { pattern, .. } => {
                            self.declare_pattern(pattern, preserve);
                        }
                        ArrayBindingElement::Rest(rest) => {
                            self.declare_pattern(&rest.pattern, preserve);
                        }
                        ArrayBindingElement::Hole(_) => {}
                    }
                }
            }
        }
    }

    fn binding_pattern(&mut self, pattern: &mut BindingPattern) {
        match pattern {
            BindingPattern::Identifier(identifier) => self.rename_binding(identifier),
            BindingPattern::Array(array) => {
                for element in &mut array.elements {
                    match element {
                        ArrayBindingElement::Binding {
                            pattern,
                            default_value,
                            ..
                        } => {
                            if let Some(default_value) = default_value {
                                self.expression(default_value);
                            }
                            self.binding_pattern(pattern);
                        }
                        ArrayBindingElement::Hole(_) => {}
                        ArrayBindingElement::Rest(rest) => {
                            self.binding_pattern(&mut rest.pattern);
                        }
                    }
                }
            }
        }
    }

    fn parameters(&mut self, parameters: &mut [Parameter], preserve: bool) {
        for parameter in parameters.iter() {
            self.declare_pattern(
                &parameter.pattern,
                preserve || !parameter.modifiers.is_empty(),
            );
        }
        for parameter in parameters {
            self.annotations(&mut parameter.annotations);
            self.optional_type(&mut parameter.type_node);
            if let Some(default_value) = &mut parameter.default_value {
                self.expression(default_value);
            }
            self.binding_pattern(&mut parameter.pattern);
        }
    }

    fn block(&mut self, block: &mut BlockStatement) {
        self.push_scope();
        self.statement_list(&mut block.statements, false);
        self.pop_scope();
    }

    fn statement_list(&mut self, statements: &mut [Statement], preserve: bool) {
        if self.hygiene_id.is_some() || self.free_values.is_some() {
            for statement in statements.iter() {
                self.declare_statement(statement, preserve);
            }
        }
        for statement in statements {
            self.statement(statement);
        }
    }

    fn declare_statement(&mut self, statement: &Statement, preserve: bool) {
        match &statement.kind {
            StatementKind::Import(import) => {
                for name in import.default_import.iter().chain(&import.namespace_import) {
                    self.declare_type(name);
                    if !import.is_type_only {
                        self.declare_value(name, true);
                        self.declare_annotation(name);
                    }
                }
                for specifier in &import.named_imports {
                    if let Some(name) = specifier
                        .local
                        .as_ref()
                        .or_else(|| specifier.imported.as_identifier())
                    {
                        self.declare_type(name);
                        if !import.is_type_only && !specifier.is_type_only {
                            self.declare_value(name, true);
                            self.declare_annotation(name);
                        }
                    }
                }
            }
            StatementKind::Export(export) => {
                if let ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) =
                    &export.kind
                {
                    self.declare_statement(inner, true);
                }
            }
            StatementKind::Function(function) => self.declare_value(&function.name, preserve),
            StatementKind::Class(class) => {
                self.declare_value(&class.name, true);
                self.declare_type(&class.name);
            }
            StatementKind::Enum(enum_declaration) => {
                self.declare_value(&enum_declaration.name, true);
                self.declare_type(&enum_declaration.name);
            }
            StatementKind::Interface(interface) => self.declare_type(&interface.name),
            StatementKind::TypeAlias(alias) => self.declare_type(&alias.name),
            StatementKind::Annotation(annotation) => {
                self.declare_value(&annotation.name, true);
                self.declare_annotation(&annotation.name);
            }
            StatementKind::Macro(macro_declaration) => {
                self.declare_value(&macro_declaration.name, true);
                self.declare_annotation(&macro_declaration.name);
            }
            StatementKind::Namespace(namespace) => {
                if let Some(root) = namespace.name.segments.first() {
                    self.declare_type(root);
                    self.declare_value(root, true);
                    self.declare_annotation(root);
                }
            }
            StatementKind::Variable(variable) => self.declare_variables(variable, preserve),
            StatementKind::Using(using) => {
                for declaration in &using.declarations {
                    self.declare_value(&declaration.name, preserve);
                }
            }
            _ => {}
        }
    }

    fn declare_variables(&mut self, variable: &VariableStatement, preserve: bool) {
        for declaration in &variable.declarations {
            self.declare_pattern(&declaration.pattern, preserve);
        }
    }

    fn variable(&mut self, variable: &mut VariableStatement) {
        for declaration in &mut variable.declarations {
            self.optional_type(&mut declaration.type_node);
            if let Some(initializer) = &mut declaration.initializer {
                self.expression(initializer);
            }
            self.binding_pattern(&mut declaration.pattern);
        }
    }

    fn statement(&mut self, statement: &mut Statement) {
        match &mut statement.kind {
            StatementKind::Import(import) => self.annotations(&mut import.annotations),
            StatementKind::Export(export) => match &mut export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => self.statement(declaration),
                ExportKind::DefaultExpression(expression) => self.expression(expression),
                ExportKind::Named { .. } | ExportKind::All { .. } => {}
            },
            StatementKind::Function(function) => {
                self.annotations(&mut function.annotations);
                self.rename_binding(&mut function.name);
                self.push_scope();
                self.type_parameters(&mut function.type_parameters);
                self.parameters(&mut function.parameters, false);
                self.optional_type(&mut function.return_type);
                self.block(&mut function.body);
                self.pop_scope();
            }
            StatementKind::Class(class) => {
                self.annotations(&mut class.annotations);
                self.push_scope();
                self.type_parameters(&mut class.type_parameters);
                self.class_heritage(&mut class.extends, &mut class.implements);
                for member in &mut class.members {
                    self.class_member(member);
                }
                self.pop_scope();
            }
            StatementKind::Enum(enum_declaration) => {
                self.annotations(&mut enum_declaration.annotations);
                self.push_scope();
                self.type_parameters(&mut enum_declaration.type_parameters);
                for member in &mut enum_declaration.members {
                    if let Some(fields) = &mut member.fields {
                        for field in fields {
                            self.type_node(&mut field.type_node);
                        }
                    }
                    if let Some(initializer) = &mut member.initializer {
                        self.expression(initializer);
                    }
                }
                self.pop_scope();
            }
            StatementKind::Interface(interface) => {
                self.annotations(&mut interface.annotations);
                self.push_scope();
                self.type_parameters(&mut interface.type_parameters);
                self.types(&mut interface.extends);
                for member in &mut interface.members {
                    self.interface_member(member);
                }
                self.pop_scope();
            }
            StatementKind::TypeAlias(alias) => self.type_alias(alias),
            StatementKind::Annotation(annotation) => {
                self.annotations(&mut annotation.annotations);
                if let Some(constructor) = &mut annotation.constructor {
                    self.push_scope();
                    self.parameters(&mut constructor.parameters, true);
                    self.pop_scope();
                }
            }
            StatementKind::Macro(macro_declaration) => {
                self.annotations(&mut macro_declaration.annotations);
                self.push_scope();
                self.type_parameters(&mut macro_declaration.type_parameters);
                self.parameters(&mut macro_declaration.parameters, false);
                self.optional_type(&mut macro_declaration.return_type);
                self.block(&mut macro_declaration.body);
                self.pop_scope();
            }
            StatementKind::Namespace(namespace) => {
                self.annotations(&mut namespace.annotations);
                self.push_scope();
                self.statement_list(&mut namespace.body, true);
                self.pop_scope();
            }
            StatementKind::DeclareGlobal(global) => {
                self.push_scope();
                self.statement_list(&mut global.body, true);
                self.pop_scope();
            }
            StatementKind::Variable(variable) => self.variable(variable),
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &mut return_statement.argument {
                    self.expression(argument);
                }
            }
            StatementKind::If(if_statement) => {
                self.expression(&mut if_statement.condition);
                self.statement(&mut if_statement.then_branch);
                if let Some(else_branch) = &mut if_statement.else_branch {
                    self.statement(else_branch);
                }
            }
            StatementKind::While(while_statement) => {
                self.expression(&mut while_statement.condition);
                self.statement(&mut while_statement.body);
            }
            StatementKind::DoWhile(do_while) => {
                self.statement(&mut do_while.body);
                self.expression(&mut do_while.condition);
            }
            StatementKind::For(for_statement) => {
                self.push_scope();
                if let Some(initializer) = &mut for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => {
                            self.declare_variables(variable, false);
                            self.variable(variable);
                        }
                        ForInitializer::Expression(expression) => self.expression(expression),
                    }
                }
                if let Some(condition) = &mut for_statement.condition {
                    self.expression(condition);
                }
                if let Some(update) = &mut for_statement.update {
                    self.expression(update);
                }
                self.statement(&mut for_statement.body);
                self.pop_scope();
            }
            StatementKind::ForIn(for_in) => {
                self.expression(&mut for_in.expression);
                self.push_scope();
                self.for_each_binding(&mut for_in.binding);
                self.statement(&mut for_in.body);
                self.pop_scope();
            }
            StatementKind::ForOf(for_of) => {
                self.expression(&mut for_of.expression);
                self.push_scope();
                self.for_each_binding(&mut for_of.binding);
                self.statement(&mut for_of.body);
                self.pop_scope();
            }
            StatementKind::Break(_) | StatementKind::Continue(_) | StatementKind::Empty => {}
            StatementKind::Try(try_statement) => {
                self.block(&mut try_statement.body);
                for clause in &mut try_statement.catch_clauses {
                    self.push_scope();
                    if let Some(parameter) = &mut clause.parameter {
                        self.declare_value(&parameter.name, false);
                        self.rename_binding(&mut parameter.name);
                        self.optional_type(&mut parameter.type_node);
                        if let Some(pattern) = &mut parameter.pattern {
                            self.pattern(pattern);
                        }
                        if let Some(guard) = &mut parameter.guard {
                            self.expression(guard);
                        }
                    }
                    self.block(&mut clause.body);
                    self.pop_scope();
                }
                if let Some(finally_body) = &mut try_statement.finally_body {
                    self.block(finally_body);
                }
            }
            StatementKind::Using(using) => {
                for declaration in &mut using.declarations {
                    self.optional_type(&mut declaration.type_node);
                    self.expression(&mut declaration.initializer);
                    self.rename_binding(&mut declaration.name);
                }
            }
            StatementKind::Block(block) => self.block(block),
            StatementKind::Expression(expression) => self.expression(&mut expression.expression),
        }
    }

    fn for_each_binding(&mut self, binding: &mut ForEachBinding) {
        match binding {
            ForEachBinding::Variable(variable) => {
                self.declare_variables(variable, false);
                self.variable(variable);
            }
            ForEachBinding::Expression(expression) => self.expression(expression),
        }
    }

    fn class_member(&mut self, member: &mut ClassMember) {
        self.annotations(&mut member.annotations);
        match &mut member.kind {
            ClassMemberKind::Field(field) => {
                self.member_name(&mut field.name);
                self.optional_type(&mut field.type_node);
                if let Some(initializer) = &mut field.initializer {
                    self.expression(initializer);
                }
            }
            ClassMemberKind::Method(method) => {
                self.member_name(&mut method.name);
                self.push_scope();
                self.type_parameters(&mut method.type_parameters);
                self.parameters(&mut method.parameters, false);
                self.optional_type(&mut method.return_type);
                self.block(&mut method.body);
                self.pop_scope();
            }
            ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                self.member_name(&mut accessor.name);
                self.push_scope();
                self.parameters(&mut accessor.parameters, false);
                self.optional_type(&mut accessor.return_type);
                if let Some(body) = &mut accessor.body {
                    self.block(body);
                }
                self.pop_scope();
            }
            ClassMemberKind::Constructor(constructor) => {
                self.push_scope();
                self.type_parameters(&mut constructor.type_parameters);
                self.parameters(&mut constructor.parameters, false);
                self.block(&mut constructor.body);
                self.pop_scope();
            }
            ClassMemberKind::IndexSignature(index) => self.index_signature(index),
            ClassMemberKind::StaticBlock(block) => self.block(&mut block.body),
        }
    }

    fn class_heritage(&mut self, extends: &mut Option<ClassHeritage>, implements: &mut [TypeNode]) {
        match extends {
            Some(ClassHeritage::Type(type_node)) => self.type_node(type_node),
            Some(ClassHeritage::Expression(expression)) => self.expression(expression),
            None => {}
        }
        self.types(implements);
    }

    fn interface_member(&mut self, member: &mut InterfaceMember) {
        self.annotations(&mut member.annotations);
        match &mut member.kind {
            InterfaceMemberKind::Field(field) => {
                self.member_name(&mut field.name);
                self.type_node(&mut field.type_node);
            }
            InterfaceMemberKind::Method(method)
            | InterfaceMemberKind::Getter(method)
            | InterfaceMemberKind::Setter(method) => {
                self.member_name(&mut method.name);
                self.push_scope();
                self.type_parameters(&mut method.type_parameters);
                self.parameters(&mut method.parameters, false);
                self.optional_type(&mut method.return_type);
                if let Some(body) = &mut method.body {
                    self.block(body);
                }
                self.pop_scope();
            }
            InterfaceMemberKind::CallSignature(signature)
            | InterfaceMemberKind::ConstructSignature(signature) => {
                self.push_scope();
                self.type_parameters(&mut signature.type_parameters);
                self.parameters(&mut signature.parameters, true);
                self.type_node(&mut signature.return_type);
                self.pop_scope();
            }
            InterfaceMemberKind::IndexSignature(index) => self.index_signature(index),
        }
    }

    fn index_signature(&mut self, index: &mut IndexSignatureDeclaration) {
        self.type_node(&mut index.parameter_type);
        self.type_node(&mut index.type_node);
    }

    fn member_name(&mut self, name: &mut MemberName) {
        if let MemberName::Computed(expression) = name {
            self.expression(expression);
        }
    }

    fn expression(&mut self, expression: &mut Expression) {
        if let Some(free) = &mut self.free_values {
            if let Some(path) = value_path(expression) {
                if !self
                    .scopes
                    .iter()
                    .any(|scope| scope.values.contains_key(&path[0]))
                {
                    free.push(path);
                }
                return;
            }
        }
        match &mut expression.kind {
            ExpressionKind::Identifier(identifier) => self.identifier(identifier),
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
                        ArrayElement::Expression(expression) => self.expression(expression),
                        ArrayElement::Spread(spread) => self.expression(&mut spread.argument),
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => self.expression(inner),
            ExpressionKind::Unary { operand, .. }
            | ExpressionKind::Update { operand, .. }
            | ExpressionKind::Await(operand) => self.expression(operand),
            ExpressionKind::Binary { left, right, .. } => {
                self.expression(left);
                self.expression(right);
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                self.expression(value);
                self.type_node(type_node);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.expression(condition);
                self.expression(when_true);
                self.expression(when_false);
            }
            ExpressionKind::Assignment { target, value, .. } => {
                self.expression(target);
                self.expression(value);
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                ..
            }
            | ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                self.expression(callee);
                self.types(type_arguments);
                for argument in arguments {
                    match argument {
                        CallArgument::Expression(expression) => self.expression(expression),
                        CallArgument::Spread(spread) => self.expression(&mut spread.argument),
                    }
                }
                if let Some(closure) = trailing_closure {
                    self.arrow(closure);
                }
            }
            ExpressionKind::Member { object, .. } => self.expression(object),
            ExpressionKind::Index { object, index, .. } => {
                self.expression(object);
                self.expression(index);
            }
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &mut yield_expression.argument {
                    self.expression(argument);
                }
            }
            ExpressionKind::Arrow(arrow) => self.arrow(arrow),
            ExpressionKind::Function(function) => {
                self.push_scope();
                self.type_parameters(&mut function.type_parameters);
                self.parameters(&mut function.parameters, false);
                self.optional_type(&mut function.return_type);
                self.block(&mut function.body);
                self.pop_scope();
            }
            ExpressionKind::Class(class) => {
                self.push_scope();
                if let Some(name) = &class.name {
                    self.declare_value(name, true);
                    self.declare_type(name);
                }
                self.type_parameters(&mut class.type_parameters);
                self.class_heritage(&mut class.extends, &mut class.implements);
                for member in &mut class.members {
                    self.class_member(member);
                }
                self.pop_scope();
            }
            ExpressionKind::Import(import) => self.expression(&mut import.argument),
            ExpressionKind::As {
                expression,
                type_node,
            } => {
                self.expression(expression);
                self.type_node(type_node);
            }
            ExpressionKind::Match(match_expression) => {
                self.expression(&mut match_expression.subject);
                for arm in &mut match_expression.arms {
                    self.push_scope();
                    self.pattern(&mut arm.pattern);
                    if let Some(guard) = &mut arm.guard {
                        self.expression(guard);
                    }
                    match &mut arm.body {
                        MatchArmBody::Expression(expression) => self.expression(expression),
                        MatchArmBody::Block(block) => self.block(block),
                    }
                    self.pop_scope();
                }
            }
            ExpressionKind::Template(template) => {
                for expression in &mut template.expressions {
                    self.expression(expression);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &mut quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.expression(&mut interpolation.expression);
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => self.annotation(annotation),
        }
    }

    fn arrow(&mut self, arrow: &mut ArrowFunctionExpression) {
        self.push_scope();
        self.type_parameters(&mut arrow.type_parameters);
        self.parameters(&mut arrow.parameters, false);
        self.optional_type(&mut arrow.return_type);
        match &mut arrow.body {
            ArrowFunctionBody::Block(block) => self.block(block),
            ArrowFunctionBody::Expression(expression) => self.expression(expression),
        }
        self.pop_scope();
    }

    fn pattern(&mut self, pattern: &mut Pattern) {
        match &mut pattern.kind {
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Literal(_)
            | PatternKind::FloatConstant(_) => {}
            PatternKind::Binding(identifier) => {
                self.declare_value(identifier, false);
                self.rename_binding(identifier);
            }
            PatternKind::Type { binding, type_node } => {
                self.type_node(type_node);
                if let Some(binding) = binding {
                    self.declare_value(binding, false);
                    self.rename_binding(binding);
                }
            }
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    self.pattern(pattern);
                }
            }
            PatternKind::Array(array) => {
                for element in &mut array.elements {
                    self.pattern(element);
                }
            }
            PatternKind::Enum { name, payload, .. } => {
                if let Some(root) = name.segments.first_mut() {
                    self.type_identifier(root);
                }
                if let Some(payload) = payload {
                    for pattern in payload {
                        self.pattern(pattern);
                    }
                }
            }
            PatternKind::Rest(pattern) => self.pattern(pattern),
        }
    }

    fn annotations(&mut self, annotations: &mut [Annotation]) {
        for annotation in annotations {
            self.annotation(annotation);
        }
    }

    fn annotation(&mut self, annotation: &mut Annotation) {
        if let Some(visit) = &mut self.visit_annotation {
            visit(annotation);
        }
        if self.free_values.is_some() {
            return;
        }
        if self.hygiene_id.is_some() {
            if let Some(root) = annotation.name.segments.first_mut() {
                if !self.placeholders.contains(&root.span)
                    && !self
                        .scopes
                        .iter()
                        .rev()
                        .any(|scope| scope.annotations.contains(&root.name))
                {
                    (self.reference)(root, false);
                }
            }
        }
        for argument in &mut annotation.arguments {
            match argument {
                AnnotationArgument::Expression(expression) => self.expression(expression),
                AnnotationArgument::Spread(spread) => self.expression(&mut spread.argument),
                AnnotationArgument::Type(type_node) => self.type_node(type_node),
            }
        }
    }

    fn type_parameters(&mut self, parameters: &mut [TypeParameter]) {
        for parameter in parameters.iter() {
            self.declare_type(&parameter.name);
        }
        for parameter in parameters {
            self.optional_type(&mut parameter.constraint);
            self.optional_type(&mut parameter.default);
        }
    }

    fn type_alias(&mut self, alias: &mut TypeAliasDeclaration) {
        self.annotations(&mut alias.annotations);
        self.push_scope();
        self.type_parameters(&mut alias.type_parameters);
        self.optional_type(&mut alias.return_type);
        match &mut alias.body {
            TypeAliasBody::Alias(type_node) => self.type_node(type_node),
            TypeAliasBody::Computation(block) => self.type_computation_block(block),
        }
        self.pop_scope();
    }

    fn types(&mut self, types: &mut [TypeNode]) {
        for type_node in types {
            self.type_node(type_node);
        }
    }

    fn optional_type(&mut self, type_node: &mut Option<TypeNode>) {
        if let Some(type_node) = type_node {
            self.type_node(type_node);
        }
    }

    fn type_function(&mut self, function: &mut TypeFunction) {
        self.push_scope();
        self.type_parameters(&mut function.type_parameters);
        for parameter in &mut function.parameters {
            self.type_node(&mut parameter.type_node);
        }
        self.type_node(&mut function.type_node);
        self.pop_scope();
    }

    fn type_node(&mut self, type_node: &mut TypeNode) {
        if self.free_values.is_some() {
            return;
        }
        match &mut type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                self.type_identifier(name);
                self.types(arguments);
            }
            TypeNodeKind::Qualified { name, arguments } => {
                if let Some(root) = name.segments.first_mut() {
                    self.type_identifier(root);
                }
                self.types(arguments);
            }
            TypeNodeKind::TypeQuery(query) => {
                if let TypeQueryOperand::EntityName(name) = &mut query.operand {
                    if let Some(root) = name.segments.first_mut() {
                        self.identifier(root);
                    }
                }
            }
            TypeNodeKind::Infer { constraint, .. } => {
                if let Some(constraint) = constraint {
                    self.type_node(constraint);
                }
            }
            TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) => {}
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner)
            | TypeNodeKind::NamedTupleElement {
                type_node: inner, ..
            } => self.type_node(inner),
            TypeNodeKind::Tuple(types)
            | TypeNodeKind::Union(types)
            | TypeNodeKind::Intersection(types) => self.types(types),
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.type_node(object_type);
                self.type_node(index_type);
            }
            TypeNodeKind::Function(function) => self.type_function(function),
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                self.type_node(check_type);
                self.type_node(extends_type);
                self.push_inferred_types(extends_type);
                self.type_node(true_type);
                self.pop_scope();
                self.type_node(false_type);
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.type_node(left);
                self.type_node(right);
            }
            TypeNodeKind::Object(object) => {
                for member in &mut object.members {
                    match &mut member.kind {
                        TypeMemberKind::Property(property) => {
                            self.type_node(&mut property.type_node)
                        }
                        TypeMemberKind::Method(method)
                        | TypeMemberKind::Getter(method)
                        | TypeMemberKind::Setter(method) => {
                            self.push_scope();
                            self.type_parameters(&mut method.type_parameters);
                            for parameter in &mut method.parameters {
                                self.type_node(&mut parameter.type_node);
                            }
                            self.optional_type(&mut method.return_type);
                            self.pop_scope();
                        }
                        TypeMemberKind::IndexSignature(index) => self.index_signature(index),
                        TypeMemberKind::CallSignature(function)
                        | TypeMemberKind::ConstructSignature(function) => {
                            self.type_function(function)
                        }
                    }
                }
            }
            TypeNodeKind::Mapped(mapped) => {
                self.type_node(&mut mapped.constraint);
                self.push_scope();
                self.declare_type(&mapped.type_parameter);
                if let Some(name_type) = &mut mapped.name_type {
                    self.type_node(name_type);
                }
                self.type_node(&mut mapped.value_type);
                self.pop_scope();
            }
            TypeNodeKind::TemplateLiteral(template) => self.types(&mut template.types),
            TypeNodeKind::Match(type_match) => {
                self.type_node(&mut type_match.subject);
                for arm in &mut type_match.arms {
                    self.type_node(&mut arm.pattern);
                    self.push_inferred_types(&arm.pattern);
                    self.optional_type(&mut arm.guard);
                    match &mut arm.body {
                        TypeMatchArmBody::Type(type_node) => self.type_node(type_node),
                        TypeMatchArmBody::Block(block) => {
                            for statement in &mut block.statements {
                                match statement {
                                    TypeMatchBlockStatement::Yield { type_node, .. }
                                    | TypeMatchBlockStatement::Return { type_node, .. }
                                    | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                        self.type_node(type_node);
                                    }
                                }
                            }
                        }
                    }
                    self.pop_scope();
                }
            }
        }
    }

    fn push_inferred_types(&mut self, type_node: &TypeNode) {
        self.push_scope();
        if self.hygiene_id.is_some() {
            self.scopes.last_mut().expect("quote scope").types =
                crate::resolve::inferred_type_names(type_node);
        }
    }

    fn type_computation_block(&mut self, block: &mut TypeComputationBlock) {
        self.push_scope();
        for statement in &block.statements {
            if let TypeComputationStatement::TypeAlias(alias) = statement {
                self.declare_type(&alias.name);
            }
        }
        for statement in &mut block.statements {
            self.type_computation_statement(statement);
        }
        self.pop_scope();
    }

    fn type_computation_statement(&mut self, statement: &mut TypeComputationStatement) {
        match statement {
            TypeComputationStatement::TypeAlias(alias) => self.type_alias(alias),
            TypeComputationStatement::Return(return_type) => {
                self.type_node(&mut return_type.type_node)
            }
            TypeComputationStatement::If(branch) => {
                self.type_node(&mut branch.condition);
                self.type_computation_block(&mut branch.then_branch);
                if let Some(branch) = &mut branch.else_branch {
                    self.type_computation_statement(branch);
                }
            }
            TypeComputationStatement::Block(block) => self.type_computation_block(block),
        }
    }
}

fn module_ast_summary(module: &ModuleInfo) -> String {
    format!(
        "{}: {} statements, {} macros, {} functions",
        module.source_path(),
        module.source_file.statements.len(),
        module.macros.len(),
        module.functions.len()
    )
}

fn truthy(value: &MacroValue) -> bool {
    match value {
        MacroValue::Undefined | MacroValue::Void | MacroValue::Null => false,
        MacroValue::Boolean(value) => *value,
        MacroValue::Float(value) => *value != 0.0 && !value.is_nan(),
        MacroValue::String(value) => !value.is_empty(),
        MacroValue::Int(value) => *value != 0,
        MacroValue::UnpairedString(_)
        | MacroValue::Array(_)
        | MacroValue::Node(_)
        | MacroValue::PreludeClass(_)
        | MacroValue::Context
        | MacroValue::SourceFile(_)
        | MacroValue::TypeChecker(_)
        | MacroValue::Diagnostic(_)
        | MacroValue::SemanticObject(_)
        | MacroValue::Promise(_)
        | MacroValue::Opaque(_) => true,
    }
}

fn macro_number(value: &MacroValue) -> Option<f64> {
    match value {
        MacroValue::Float(value) => Some(*value),
        MacroValue::Boolean(value) => Some(if *value { 1.0 } else { 0.0 }),
        _ => None,
    }
}

fn evaluate_binary(
    span: Span,
    operator: BinaryOperator,
    left: MacroValue,
    right: MacroValue,
) -> MacroResult<MacroValue> {
    if let (MacroValue::Int(left), MacroValue::Int(right)) = (&left, &right) {
        if crate::operator::is_arithmetic_operator(operator)
            || crate::operator::is_bitwise_operator(operator)
        {
            use BinaryOperator::*;
            let overflow = || MacroError::new(span, "macro-execution", "Int arithmetic overflow");
            let divide_by_zero =
                || MacroError::new(span, "macro-execution", "Int cannot divide by zero");
            let result = match operator {
                Add => left.checked_add(*right).ok_or_else(overflow)?,
                Subtract => left.checked_sub(*right).ok_or_else(overflow)?,
                Multiply => left.checked_mul(*right).ok_or_else(overflow)?,
                Divide | Remainder if *right == 0 => return Err(divide_by_zero()),
                Divide => left.checked_div(*right).ok_or_else(overflow)?,
                Remainder => left.checked_rem(*right).ok_or_else(overflow)?,
                Exponent if *right < 0 => {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "Int exponent must be non-negative",
                    ))
                }
                Exponent => {
                    let exponent = u32::try_from(*right).map_err(|_| overflow())?;
                    left.checked_pow(exponent).ok_or_else(overflow)?
                }
                ShiftLeft | ShiftRight | UnsignedShiftRight if *right < 0 || *right >= 64 => {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "Int shift count must be between 0 and 63",
                    ))
                }
                ShiftLeft => left << (*right as u32),
                ShiftRight => left >> (*right as u32),
                UnsignedShiftRight => ((*left as u64) >> (*right as u32)) as i64,
                BitwiseAnd => left & right,
                BitwiseOr => left | right,
                BitwiseXor => left ^ right,
                _ => {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "unsupported Int binary operator",
                    ))
                }
            };
            return Ok(MacroValue::Int(result));
        }
    }
    match operator {
        BinaryOperator::Add => match (left, right) {
            (MacroValue::Float(left), MacroValue::Float(right)) => {
                Ok(MacroValue::Float(left + right))
            }
            (MacroValue::String(left), MacroValue::String(right)) => {
                Ok(MacroValue::String(left + &right))
            }
            (left, right) => {
                let (Some(left_units), Some(right_units)) =
                    (left.string_units(), right.string_units())
                else {
                    return Err(binary_type_error(span, "+", &left, &right));
                };
                Ok(MacroValue::from_utf16_string(
                    left_units.chain(right_units).collect(),
                ))
            }
        },
        BinaryOperator::Subtract
        | BinaryOperator::Multiply
        | BinaryOperator::Divide
        | BinaryOperator::Remainder
        | BinaryOperator::Exponent
        | BinaryOperator::ShiftLeft
        | BinaryOperator::ShiftRight
        | BinaryOperator::UnsignedShiftRight
        | BinaryOperator::BitwiseAnd
        | BinaryOperator::BitwiseOr
        | BinaryOperator::BitwiseXor => {
            let Some(left_number) = macro_number(&left) else {
                return Err(binary_type_error(span, "numeric", &left, &right));
            };
            let Some(right_number) = macro_number(&right) else {
                return Err(binary_type_error(span, "numeric", &left, &right));
            };
            let result = match operator {
                BinaryOperator::Subtract => left_number - right_number,
                BinaryOperator::Multiply => left_number * right_number,
                BinaryOperator::Divide => left_number / right_number,
                BinaryOperator::Remainder => left_number % right_number,
                BinaryOperator::Exponent => left_number.powf(right_number),
                BinaryOperator::ShiftLeft => ((left_number as i64) << (right_number as u32)) as f64,
                BinaryOperator::ShiftRight => {
                    ((left_number as i64) >> (right_number as u32)) as f64
                }
                BinaryOperator::UnsignedShiftRight => {
                    ((left_number as u64) >> (right_number as u32)) as f64
                }
                BinaryOperator::BitwiseAnd => ((left_number as i64) & (right_number as i64)) as f64,
                BinaryOperator::BitwiseOr => ((left_number as i64) | (right_number as i64)) as f64,
                BinaryOperator::BitwiseXor => ((left_number as i64) ^ (right_number as i64)) as f64,
                _ => unreachable!(),
            };
            if !result.is_finite() {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    "macro numeric operation did not produce a finite Number",
                ));
            }
            Ok(MacroValue::Float(result))
        }
        BinaryOperator::Equal | BinaryOperator::StrictEqual => {
            Ok(MacroValue::Boolean(macro_values_equal(&left, &right)))
        }
        BinaryOperator::NotEqual | BinaryOperator::StrictNotEqual => {
            Ok(MacroValue::Boolean(!macro_values_equal(&left, &right)))
        }
        BinaryOperator::Less
        | BinaryOperator::LessEqual
        | BinaryOperator::Greater
        | BinaryOperator::GreaterEqual => {
            if let Some(ordering) = semantic_type_values_compare(&left, &right) {
                return Ok(MacroValue::Boolean(match operator {
                    BinaryOperator::Less => ordering == "Ordering.Less",
                    BinaryOperator::LessEqual => {
                        ordering == "Ordering.Less" || ordering == "Ordering.Equal"
                    }
                    BinaryOperator::Greater => ordering == "Ordering.Greater",
                    BinaryOperator::GreaterEqual => {
                        ordering == "Ordering.Greater" || ordering == "Ordering.Equal"
                    }
                    _ => unreachable!(),
                }));
            }
            let ordering = match (&left, &right) {
                (MacroValue::Float(left), MacroValue::Float(right)) => left.partial_cmp(right),
                (MacroValue::Int(left), MacroValue::Int(right)) => Some(left.cmp(right)),
                _ => {
                    let (Some(left_units), Some(right_units)) =
                        (left.string_units(), right.string_units())
                    else {
                        return Err(binary_type_error(span, "comparison", &left, &right));
                    };
                    Some(left_units.cmp(right_units))
                }
            };
            let Some(ordering) = ordering else {
                return Ok(MacroValue::Boolean(false));
            };
            Ok(MacroValue::Boolean(match operator {
                BinaryOperator::Less => ordering.is_lt(),
                BinaryOperator::LessEqual => ordering.is_le(),
                BinaryOperator::Greater => ordering.is_gt(),
                BinaryOperator::GreaterEqual => ordering.is_ge(),
                _ => unreachable!(),
            }))
        }
        BinaryOperator::LogicalAnd
        | BinaryOperator::LogicalOr
        | BinaryOperator::NullishCoalescing => unreachable!(),
    }
}

fn binary_type_error(
    span: Span,
    operator: &str,
    left: &MacroValue,
    right: &MacroValue,
) -> MacroError {
    MacroError::new(
        span,
        "macro-execution",
        format!(
            "macro operator {operator} cannot combine {} and {}",
            left.type_description(),
            right.type_description()
        ),
    )
}

fn macro_array_index(key: &MacroValue, span: Span) -> MacroResult<usize> {
    let MacroValue::Int(index) = key else {
        return Err(MacroError::new(
            span,
            "macro-execution",
            crate::evaluation::INVALID_ARRAY_INDEX,
        ));
    };
    crate::evaluation::array_index(*index)
        .map_err(|message| MacroError::new(span, "macro-execution", message))
}

fn macro_values_equal(left: &MacroValue, right: &MacroValue) -> bool {
    match (left, right) {
        (MacroValue::Undefined, MacroValue::Undefined)
        | (MacroValue::Void, MacroValue::Void)
        | (MacroValue::Null, MacroValue::Null) => true,
        (MacroValue::Array(left), MacroValue::Array(right)) => left.identical(right),
        (MacroValue::Boolean(left), MacroValue::Boolean(right)) => left == right,
        (MacroValue::Float(left), MacroValue::Float(right)) => left == right,
        (MacroValue::Int(left), MacroValue::Int(right)) => left == right,
        (MacroValue::String(left), MacroValue::String(right)) => left == right,
        (MacroValue::UnpairedString(left), MacroValue::UnpairedString(right)) => left == right,
        (MacroValue::PreludeClass(left), MacroValue::PreludeClass(right)) => left == right,
        (MacroValue::SemanticObject(_), MacroValue::SemanticObject(_)) => {
            semantic_values_equal_values(left, right)
        }
        (MacroValue::Opaque(left), MacroValue::Opaque(right)) => {
            let left = left.strip_prefix("enum:").unwrap_or(left);
            let right = right.strip_prefix("enum:").unwrap_or(right);
            left == right
        }
        (MacroValue::Node(left), MacroValue::Node(right)) => {
            left.kind_name() == right.kind_name() && macro_nodes_equal(left, right)
        }
        _ => false,
    }
}

fn macro_nodes_equal(left: &MacroNode, right: &MacroNode) -> bool {
    match (left, right) {
        (MacroNode::Identifier(left), MacroNode::Identifier(right)) => left == right,
        (MacroNode::Type(left), MacroNode::Type(right)) => left == right,
        (MacroNode::Statement(left), MacroNode::Statement(right)) => left == right,
        (MacroNode::Import(left), MacroNode::Import(right)) => left == right,
        (MacroNode::Expression(left), MacroNode::Expression(right)) => left == right,
        _ => false,
    }
}

fn macro_value_to_string(value: &MacroValue, span: Span) -> MacroResult<Utf16String> {
    match value {
        MacroValue::String(value) => Ok(value.as_str().into()),
        MacroValue::UnpairedString(value) => Ok(value.clone()),
        MacroValue::Float(value) => Ok(format_number(*value).into()),
        MacroValue::Int(value) => Ok(value.to_string().into()),
        MacroValue::Boolean(value) => Ok(value.to_string().into()),
        MacroValue::Null => Ok("null".into()),
        MacroValue::Undefined | MacroValue::Void => Ok("undefined".into()),
        other => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} cannot be converted to a String in a macro",
                other.type_description()
            ),
        )),
    }
}

fn unpaired_string_error(span: Span, operation: &str) -> MacroError {
    MacroError::new(
        span,
        "macro-execution",
        format!("{operation} cannot accept a String with unpaired UTF-16 surrogates"),
    )
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

fn primitive_to_string_radix(span: Span, arguments: &[MacroValue]) -> MacroResult<u32> {
    let value = match arguments.first() {
        None | Some(MacroValue::Undefined) => return Ok(10),
        Some(MacroValue::Int(value)) => *value as f64,
        Some(MacroValue::Float(value)) => *value,
        Some(other) => {
            return Err(MacroError::new(
                span,
                "macro-argument-type",
                format!(
                    "`toString` radix must be a Number, got {}",
                    other.type_description()
                ),
            ));
        }
    };
    let radix = if value.is_finite() {
        value.trunc()
    } else {
        f64::NAN
    };
    if !(2.0..=36.0).contains(&radix) {
        return Err(MacroError::new(
            span,
            "macro-execution",
            "`toString` radix must be between 2 and 36",
        ));
    }
    Ok(radix as u32)
}

fn format_number_radix(value: f64, radix: u32) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value == f64::INFINITY {
        return "Infinity".to_owned();
    }
    if value == f64::NEG_INFINITY {
        return "-Infinity".to_owned();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    if radix == 10 {
        return format_number(value);
    }
    let integer = value.trunc() as i128;
    let negative = integer < 0;
    let mut value = integer.unsigned_abs();
    let mut digits = Vec::new();
    while value != 0 {
        let digit = (value % radix as u128) as u8;
        digits.push(char::from(
            b"0123456789abcdefghijklmnopqrstuvwxyz"[digit as usize],
        ));
        value /= radix as u128;
    }
    if digits.is_empty() {
        digits.push('0');
    }
    if negative {
        digits.push('-');
    }
    digits.iter().rev().collect()
}

fn identifier_from_value(value: &MacroValue, span: Span) -> MacroResult<Identifier> {
    match value {
        MacroValue::String(name) => Ok(Identifier::new(span, name.clone())),
        MacroValue::UnpairedString(_) => Err(unpaired_string_error(span, "an Identifier factory")),
        MacroValue::Node(MacroNode::Identifier(identifier)) => Ok(identifier.clone()),
        other => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "an Identifier factory expects a String or Identifier, got {}",
                other.type_description()
            ),
        )),
    }
}

fn node_identifier(node: &MacroNode) -> Option<Identifier> {
    match node {
        MacroNode::Identifier(id) => Some(id.clone()),
        MacroNode::Statement(statement) => match &statement.kind {
            StatementKind::Class(d) => Some(d.name.clone()),
            StatementKind::Interface(d) => Some(d.name.clone()),
            StatementKind::Enum(d) => Some(d.name.clone()),
            StatementKind::Function(d) => Some(d.name.clone()),
            StatementKind::TypeAlias(d) => Some(d.name.clone()),
            StatementKind::Macro(d) => Some(d.name.clone()),
            _ => None,
        },
        MacroNode::ClassMember(member) => match &member.kind {
            ClassMemberKind::Field(f) => f.name.as_identifier().cloned(),
            ClassMemberKind::Method(m) => m.name.as_identifier().cloned(),
            ClassMemberKind::Getter(g) | ClassMemberKind::Setter(g) => {
                g.name.as_identifier().cloned()
            }
            _ => None,
        },
        MacroNode::InterfaceMember(member) => match &member.kind {
            InterfaceMemberKind::Field(f) => f.name.as_identifier().cloned(),
            InterfaceMemberKind::Method(m)
            | InterfaceMemberKind::Getter(m)
            | InterfaceMemberKind::Setter(m) => m.name.as_identifier().cloned(),
            _ => None,
        },
        MacroNode::Parameter(p) => p.pattern.as_identifier().cloned(),
        MacroNode::Annotation(a) => a.name.segments.last().cloned(),
        MacroNode::Type(t) => match &t.kind {
            TypeNodeKind::Named { name, .. } => Some(name.clone()),
            _ => None,
        },
        MacroNode::Import(i) => i.named_imports.first().and_then(|s| {
            s.local
                .clone()
                .or_else(|| s.imported.as_identifier().cloned())
        }),
        _ => None,
    }
}

fn read_node_method_value(
    node: &MacroNode,
    name: &str,
    _arguments: &[MacroValue],
    span: Span,
) -> MacroResult<MacroValue> {
    let collection = |items: Vec<MacroNode>| {
        Ok(MacroValue::Array(
            items.into_iter().map(MacroValue::Node).collect(),
        ))
    };
    match node {
        MacroNode::Statement(statement) => match (&statement.kind, name) {
            (StatementKind::Class(class), "getExpression" | "getIdentifier") => {
                Ok(MacroValue::Node(MacroNode::Identifier(class.name.clone())))
            }
            (StatementKind::Class(class), "getMembers") => collection(
                class
                    .members
                    .iter()
                    .cloned()
                    .map(MacroNode::ClassMember)
                    .collect(),
            ),
            (StatementKind::Class(class), "getTypeParameters") => collection(
                class
                    .type_parameters
                    .iter()
                    .map(|tp| {
                        MacroNode::Type(Box::new(TypeNode {
                            span: tp.span,
                            kind: TypeNodeKind::Named {
                                name: tp.name.clone(),
                                arguments: Vec::new(),
                            },
                        }))
                    })
                    .collect(),
            ),
            (StatementKind::Class(class), "getAnnotations") => collection(
                class
                    .annotations
                    .iter()
                    .cloned()
                    .map(MacroNode::Annotation)
                    .collect(),
            ),
            (StatementKind::Class(class), "getExtends") => Ok(class
                .extends
                .as_ref()
                .map(|heritage| match heritage {
                    ClassHeritage::Type(t) => {
                        MacroValue::Node(MacroNode::Type(Box::new(t.clone())))
                    }
                    ClassHeritage::Expression(e) => {
                        MacroValue::Node(MacroNode::Expression(Box::new(e.clone())))
                    }
                })
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Interface(interface), "getIdentifier") => Ok(MacroValue::Node(
                MacroNode::Identifier(interface.name.clone()),
            )),
            (StatementKind::Interface(interface), "getMembers") => collection(
                interface
                    .members
                    .iter()
                    .cloned()
                    .map(MacroNode::InterfaceMember)
                    .collect(),
            ),
            (StatementKind::Interface(interface), "getExtends") => collection(
                interface
                    .extends
                    .iter()
                    .cloned()
                    .map(|t| MacroNode::Type(Box::new(t)))
                    .collect(),
            ),
            (StatementKind::Interface(interface), "getAnnotations") => collection(
                interface
                    .annotations
                    .iter()
                    .cloned()
                    .map(MacroNode::Annotation)
                    .collect(),
            ),
            (StatementKind::Enum(decl), "getIdentifier") => {
                Ok(MacroValue::Node(MacroNode::Identifier(decl.name.clone())))
            }
            (StatementKind::Enum(decl), "getMembers") => collection(
                decl.members
                    .iter()
                    .cloned()
                    .map(|m| {
                        MacroNode::Statement(Box::new(Statement {
                            span: m.span,
                            kind: StatementKind::Enum(EnumDeclaration {
                                span: m.span,
                                annotations: Vec::new(),
                                name: m.name.clone(),
                                type_parameters: Vec::new(),
                                members: vec![m],
                            }),
                        }))
                    })
                    .collect(),
            ),
            (StatementKind::Function(function), "getIdentifier") => Ok(MacroValue::Node(
                MacroNode::Identifier(function.name.clone()),
            )),
            (StatementKind::Function(function), "getParameters") => collection(
                function
                    .parameters
                    .iter()
                    .cloned()
                    .map(MacroNode::Parameter)
                    .collect(),
            ),
            (StatementKind::Function(function), "getReturnType") => Ok(function
                .return_type
                .clone()
                .map(|t| MacroValue::Node(MacroNode::Type(Box::new(t))))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Function(function), "getBody") => Ok(MacroValue::Node(
                MacroNode::Statement(Box::new(Statement {
                    span: function.body.span,
                    kind: StatementKind::Block(function.body.clone()),
                })),
            )),
            (StatementKind::Function(function), "getAnnotations") => collection(
                function
                    .annotations
                    .iter()
                    .cloned()
                    .map(MacroNode::Annotation)
                    .collect(),
            ),
            (StatementKind::Macro(macro_declaration), "getIdentifier") => Ok(MacroValue::Node(
                MacroNode::Identifier(macro_declaration.name.clone()),
            )),
            (StatementKind::Macro(macro_declaration), "getParameters") => collection(
                macro_declaration
                    .parameters
                    .iter()
                    .cloned()
                    .map(MacroNode::Parameter)
                    .collect(),
            ),
            (StatementKind::Macro(macro_declaration), "getReturnType") => Ok(macro_declaration
                .return_type
                .clone()
                .map(|t| MacroValue::Node(MacroNode::Type(Box::new(t))))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Macro(macro_declaration), "getBody") => {
                Ok(block_as_statement(&macro_declaration.body))
            }
            (StatementKind::Macro(macro_declaration), "getAnnotations") => collection(
                macro_declaration
                    .annotations
                    .iter()
                    .cloned()
                    .map(MacroNode::Annotation)
                    .collect(),
            ),
            (StatementKind::Block(block), "getStatements") => collection(
                block
                    .statements
                    .iter()
                    .cloned()
                    .map(|s| MacroNode::Statement(Box::new(s)))
                    .collect(),
            ),
            (StatementKind::Variable(variable), "getPattern") => Ok(variable
                .declarations
                .first()
                .map(|d| {
                    MacroValue::Node(MacroNode::Identifier(
                        d.pattern
                            .as_identifier()
                            .cloned()
                            .unwrap_or_else(|| Identifier::new(variable.span, "")),
                    ))
                })
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Variable(variable), "getType") => Ok(variable
                .declarations
                .first()
                .and_then(|d| d.type_node.as_ref())
                .map(|t| MacroValue::Node(MacroNode::Type(Box::new(t.clone()))))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Variable(variable), "getInitializer") => Ok(variable
                .declarations
                .first()
                .and_then(|d| d.initializer.as_ref())
                .map(|e| MacroValue::Node(MacroNode::Expression(Box::new(e.clone()))))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Variable(variable), "getVariableKind") => Ok(MacroValue::String(
                if variable.kind == VariableKind::Const {
                    "VariableKind.Const"
                } else {
                    "VariableKind.Let"
                }
                .to_owned(),
            )),
            (StatementKind::Expression(expr), "getExpression") => Ok(MacroValue::Node(
                MacroNode::Expression(Box::new(expr.expression.clone())),
            )),
            (StatementKind::Return(ret), "getValue") => Ok(ret
                .argument
                .as_ref()
                .map(|e| MacroValue::Node(MacroNode::Expression(Box::new(e.clone()))))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::If(branch), "getCondition") => Ok(MacroValue::Node(
                MacroNode::Expression(Box::new(branch.condition.clone())),
            )),
            (StatementKind::If(branch), "getThenBranch") => Ok(MacroValue::Node(
                MacroNode::Statement(branch.then_branch.clone()),
            )),
            (StatementKind::If(branch), "getElseBranch") => Ok(branch
                .else_branch
                .as_ref()
                .map(|s| MacroValue::Node(MacroNode::Statement(s.clone())))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::While(loop_statement), "getCondition") => Ok(MacroValue::Node(
                MacroNode::Expression(Box::new(loop_statement.condition.clone())),
            )),
            (StatementKind::While(loop_statement), "getBody") => Ok(MacroValue::Node(
                MacroNode::Statement(loop_statement.body.clone()),
            )),
            (StatementKind::Import(import), "getFrom") => {
                Ok(MacroValue::String(import.source.value.clone()))
            }
            (StatementKind::Import(import), "getDefaultImport") => Ok(import
                .default_import
                .clone()
                .map(|id| MacroValue::Node(MacroNode::Identifier(id)))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Import(import), "getNamespaceImport") => Ok(import
                .namespace_import
                .clone()
                .map(|id| MacroValue::Node(MacroNode::Identifier(id)))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Import(import), "getSpecifiers") => collection(
                import
                    .named_imports
                    .iter()
                    .cloned()
                    .map(|s| {
                        MacroNode::Statement(Box::new(Statement {
                            span: s.span,
                            kind: StatementKind::Import(ImportDeclaration {
                                span: s.span,
                                annotations: Vec::new(),
                                is_type_only: false,
                                default_import: None,
                                namespace_import: None,
                                named_imports: vec![s],
                                source: StringLiteral {
                                    span: Span::empty(0),
                                    value: String::new(),
                                },
                            }),
                        }))
                    })
                    .collect(),
            ),
            _ => read_statement_member(
                span,
                &Statement {
                    span: statement.span,
                    kind: statement.kind.clone(),
                },
                name,
            )
            .map_err(|_| {
                MacroError::new(
                    span,
                    "macro-execution",
                    format!("unknown AST node method `{name}`"),
                )
            }),
        },
        MacroNode::Expression(expression) => match (&expression.kind, name) {
            (ExpressionKind::Call { callee, .. }, "getCallee") => {
                Ok(MacroValue::Node(MacroNode::Expression(callee.clone())))
            }
            (
                ExpressionKind::Call {
                    arguments: args, ..
                },
                "getArguments",
            ) => collection(
                args.iter()
                    .filter_map(|a| match a {
                        CallArgument::Expression(e) => {
                            Some(MacroNode::Expression(Box::new(e.clone())))
                        }
                        _ => None,
                    })
                    .collect(),
            ),
            (ExpressionKind::Call { type_arguments, .. }, "getTypeArguments") => collection(
                type_arguments
                    .iter()
                    .cloned()
                    .map(|t| MacroNode::Type(Box::new(t)))
                    .collect(),
            ),
            (ExpressionKind::Member { object, .. }, "getObject" | "getExpression") => {
                Ok(MacroValue::Node(MacroNode::Expression(object.clone())))
            }
            (ExpressionKind::Member { property, .. }, "getProperty" | "getIdentifier") => {
                Ok(MacroValue::Node(MacroNode::Identifier(property.clone())))
            }
            (ExpressionKind::Index { object, .. }, "getObject") => {
                Ok(MacroValue::Node(MacroNode::Expression(object.clone())))
            }
            (ExpressionKind::Index { index, .. }, "getIndex") => {
                Ok(MacroValue::Node(MacroNode::Expression(index.clone())))
            }
            (ExpressionKind::Binary { left, .. }, "getLeft") => {
                Ok(MacroValue::Node(MacroNode::Expression(left.clone())))
            }
            (ExpressionKind::Binary { right, .. }, "getRight") => {
                Ok(MacroValue::Node(MacroNode::Expression(right.clone())))
            }
            (ExpressionKind::Assignment { target, .. }, "getTarget") => {
                Ok(MacroValue::Node(MacroNode::Expression(target.clone())))
            }
            (ExpressionKind::Assignment { value, .. }, "getValue") => {
                Ok(MacroValue::Node(MacroNode::Expression(value.clone())))
            }
            (ExpressionKind::Conditional { condition, .. }, "getCondition") => {
                Ok(MacroValue::Node(MacroNode::Expression(condition.clone())))
            }
            (ExpressionKind::Conditional { when_true, .. }, "getThen") => {
                Ok(MacroValue::Node(MacroNode::Expression(when_true.clone())))
            }
            (ExpressionKind::Conditional { when_false, .. }, "getElse") => {
                Ok(MacroValue::Node(MacroNode::Expression(when_false.clone())))
            }
            (ExpressionKind::ArrayLiteral(elements), "getElements") => collection(
                elements
                    .iter()
                    .filter_map(|e| match e {
                        ArrayElement::Expression(e) => {
                            Some(MacroNode::Expression(Box::new(e.clone())))
                        }
                        _ => None,
                    })
                    .collect(),
            ),
            (ExpressionKind::Identifier(id), "getIdentifier" | "getExpression") => {
                Ok(MacroValue::Node(MacroNode::Identifier(id.clone())))
            }
            (
                ExpressionKind::As {
                    expression: inner, ..
                },
                "getExpression",
            ) => Ok(MacroValue::Node(MacroNode::Expression(inner.clone()))),
            (ExpressionKind::As { type_node, .. }, "getType" | "getTypeNode") => Ok(
                MacroValue::Node(MacroNode::Type(Box::new(type_node.clone()))),
            ),
            (ExpressionKind::InstanceOf { value, .. }, "getExpression") => {
                Ok(MacroValue::Node(MacroNode::Expression(value.clone())))
            }
            (ExpressionKind::InstanceOf { type_node, .. }, "getType" | "getTypeNode") => Ok(
                MacroValue::Node(MacroNode::Type(Box::new(type_node.clone()))),
            ),
            (ExpressionKind::Unary { operand, .. }, "getExpression") => {
                Ok(MacroValue::Node(MacroNode::Expression(operand.clone())))
            }
            (ExpressionKind::Update { operand, .. }, "getExpression") => {
                Ok(MacroValue::Node(MacroNode::Expression(operand.clone())))
            }
            (ExpressionKind::Parenthesized(inner), "getExpression") => {
                Ok(MacroValue::Node(MacroNode::Expression(inner.clone())))
            }
            (ExpressionKind::This, "toString") => Ok(MacroValue::String("this".to_owned())),
            (ExpressionKind::Super, "toString") => Ok(MacroValue::String("super".to_owned())),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::Type(type_node) => match (&type_node.kind, name) {
            (TypeNodeKind::Named { arguments, .. }, "getTypeArguments") => collection(
                arguments
                    .iter()
                    .cloned()
                    .map(|t| MacroNode::Type(Box::new(t)))
                    .collect(),
            ),
            (TypeNodeKind::Named { name: id, .. }, "getTarget" | "getIdentifier") => {
                Ok(MacroValue::Node(MacroNode::Identifier(id.clone())))
            }
            (TypeNodeKind::Array(_) | TypeNodeKind::Readonly(_), "getElementType") => {
                Ok(MacroValue::String(node_to_source(node)))
            }
            (
                TypeNodeKind::Union(types)
                | TypeNodeKind::Intersection(types)
                | TypeNodeKind::Tuple(types),
                "getTypes" | "getElements",
            ) => collection(
                types
                    .iter()
                    .cloned()
                    .map(|t| MacroNode::Type(Box::new(t)))
                    .collect(),
            ),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::ClassMember(member) => match name {
            "getIdentifier" | "getName" => Ok(node_identifier(node)
                .map(|id| MacroValue::Node(MacroNode::Identifier(id)))
                .unwrap_or_else(|| MacroValue::String(String::new()))),
            _ => read_class_member(span, member, name),
        },
        MacroNode::InterfaceMember(_member) => match name {
            "getIdentifier" | "getName" => Ok(node_identifier(node)
                .map(|id| MacroValue::Node(MacroNode::Identifier(id)))
                .unwrap_or_else(|| MacroValue::String(String::new()))),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::Parameter(parameter) => match name {
            "getPattern" => Ok(MacroValue::Node(MacroNode::Identifier(
                parameter
                    .pattern
                    .as_identifier()
                    .cloned()
                    .unwrap_or_else(|| Identifier::new(parameter.span, "")),
            ))),
            "getType" => Ok(parameter
                .type_node
                .clone()
                .map(|t| MacroValue::Node(MacroNode::Type(Box::new(t))))
                .unwrap_or(MacroValue::Undefined)),
            "getDefaultValue" => Ok(parameter
                .default_value
                .clone()
                .map(|e| MacroValue::Node(MacroNode::Expression(Box::new(e))))
                .unwrap_or(MacroValue::Undefined)),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::Annotation(annotation) => match name {
            "getExpression" => Ok(MacroValue::Node(MacroNode::Identifier(
                annotation
                    .name
                    .segments
                    .last()
                    .cloned()
                    .unwrap_or_else(|| Identifier::new(annotation.span, "")),
            ))),
            "getArguments" => collection(
                annotation
                    .arguments
                    .iter()
                    .filter_map(|a| match a {
                        AnnotationArgument::Expression(e) => {
                            Some(MacroNode::Expression(Box::new(e.clone())))
                        }
                        _ => None,
                    })
                    .collect(),
            ),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::Import(import) => match name {
            "getFrom" => Ok(MacroValue::String(import.source.value.clone())),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::SourceFile(file) => match name {
            "getStatements" => collection(
                file.statements
                    .iter()
                    .cloned()
                    .map(|s| MacroNode::Statement(Box::new(s)))
                    .collect(),
            ),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::Identifier(id) => match name {
            "getName" => Ok(MacroValue::String(id.name.clone())),
            _ => Ok(MacroValue::String(id.name.clone())),
        },
        MacroNode::Pattern(pattern) => Ok(MacroValue::String(pattern_to_source(pattern))),
    }
}

fn mutate_node(
    node: &MacroNode,
    name: &str,
    arguments: &[MacroValue],
    span: Span,
) -> MacroResult<MacroNode> {
    let mut node = node.clone();
    let string_arg = || {
        arguments.first().and_then(|value| match value {
            MacroValue::String(text) => Some(text.clone()),
            _ => None,
        })
    };
    let node_arg = || {
        arguments.first().cloned().and_then(|value| match value {
            MacroValue::Node(n) => Some(n),
            _ => None,
        })
    };
    match (&mut node, name) {
        (MacroNode::Identifier(id), "setName") | (MacroNode::Identifier(id), "setValue") => {
            if let Some(text) = string_arg() {
                id.name = text;
            }
        }
        (MacroNode::Statement(statement), "setName") => match &mut statement.kind {
            StatementKind::Class(d) => {
                if let Some(t) = string_arg() {
                    d.name.name = t;
                }
            }
            StatementKind::Interface(d) => {
                if let Some(t) = string_arg() {
                    d.name.name = t;
                }
            }
            StatementKind::Enum(d) => {
                if let Some(t) = string_arg() {
                    d.name.name = t;
                }
            }
            StatementKind::Function(d) => {
                if let Some(t) = string_arg() {
                    d.name.name = t;
                }
            }
            StatementKind::Macro(d) => {
                if let Some(t) = string_arg() {
                    d.name.name = t;
                }
            }
            StatementKind::TypeAlias(d) => {
                if let Some(t) = string_arg() {
                    d.name.name = t;
                }
            }
            _ => {}
        },
        (MacroNode::Statement(statement), "setType") => {
            if let StatementKind::TypeAlias(a) = &mut statement.kind {
                if let Some(MacroNode::Type(t)) = node_arg() {
                    a.body = TypeAliasBody::Alias(*t);
                }
            }
        }
        (MacroNode::Statement(statement), "setIdentifier") => {
            if let (Some(MacroNode::Identifier(id)), StatementKind::Class(c)) =
                (node_arg(), &mut statement.kind)
            {
                c.name = id;
            }
        }
        (MacroNode::Statement(statement), "setExpression") => match &mut statement.kind {
            StatementKind::Expression(e) => {
                if let Some(MacroNode::Expression(x)) = node_arg() {
                    e.expression = *x;
                }
            }
            StatementKind::Return(r) => {
                if let Some(MacroNode::Expression(x)) = node_arg() {
                    r.argument = Some(*x);
                }
            }
            _ => {}
        },
        (MacroNode::Statement(statement), "setCondition") => {
            if let (Some(MacroNode::Expression(x)), StatementKind::If(i)) =
                (node_arg(), &mut statement.kind)
            {
                i.condition = *x;
            }
        }
        (MacroNode::Statement(statement), "setThenBranch") => {
            if let (Some(MacroNode::Statement(x)), StatementKind::If(i)) =
                (node_arg(), &mut statement.kind)
            {
                i.then_branch = x;
            }
        }
        (MacroNode::Statement(statement), "setFunctionBody") => {
            let _ = statement;
        }
        (MacroNode::Expression(expression), "setValue") => {
            let value = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
            match &mut expression.kind {
                ExpressionKind::IntLiteral(text) => {
                    if let MacroValue::Int(n) = value {
                        *text = n.to_string();
                    }
                }
                ExpressionKind::FloatLiteral(text) => {
                    if let MacroValue::Float(n) = value {
                        *text = format_number(n);
                    }
                }
                ExpressionKind::StringLiteral(s) => {
                    if let MacroValue::String(t) = value {
                        s.value = t;
                    }
                }
                ExpressionKind::BooleanLiteral(b) => *b = truthy(&value),
                ExpressionKind::Identifier(id) => {
                    if let MacroValue::String(t) = value {
                        id.name = t;
                    }
                }
                _ => {}
            }
        }
        (MacroNode::Expression(expression), "setCallee") => {
            if let (Some(MacroNode::Expression(x)), ExpressionKind::Call { callee, .. }) =
                (node_arg(), &mut expression.kind)
            {
                *callee = x;
            }
        }
        (MacroNode::Expression(expression), "setExpression") => match &mut expression.kind {
            ExpressionKind::Await(inner) | ExpressionKind::Parenthesized(inner) => {
                if let Some(MacroNode::Expression(x)) = node_arg() {
                    *inner = x;
                }
            }
            _ => {}
        },
        (MacroNode::Type(type_node), "setTarget") => {
            if let (Some(MacroNode::Identifier(x)), TypeNodeKind::Named { name, .. }) =
                (node_arg(), &mut type_node.kind)
            {
                *name = x;
            }
        }
        (MacroNode::Type(type_node), "setTypeArguments") => {
            if let (Some(MacroValue::Array(values)), TypeNodeKind::Named { arguments, .. }) =
                (arguments.first().cloned(), &mut type_node.kind)
            {
                arguments.clear();
                for value in values.snapshot().iter() {
                    if let MacroValue::Node(MacroNode::Type(t)) = value {
                        arguments.push((**t).clone());
                    }
                }
            }
        }
        (MacroNode::ClassMember(member), "setName") => {
            if let Some(text) = string_arg() {
                if let Some(id) = node_identifier(&MacroNode::ClassMember(member.clone())) {
                    let _ = id;
                    match &mut member.kind {
                        ClassMemberKind::Field(f) => {
                            if let MemberName::Identifier(id) = &mut f.name {
                                id.name = text;
                            }
                        }
                        ClassMemberKind::Method(m) => {
                            if let MemberName::Identifier(id) = &mut m.name {
                                id.name = text;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        _ => {
            let _ = span;
        }
    }
    Ok(node)
}

fn node_span(node: &MacroNode) -> Span {
    match node {
        MacroNode::SourceFile(file) => file.span,
        MacroNode::Statement(statement) => statement.span,
        MacroNode::Import(import) => import.span,
        MacroNode::Type(type_node) => type_node.span,
        MacroNode::Expression(expression) => expression.span,
        MacroNode::Pattern(pattern) => pattern.span,
        MacroNode::Identifier(identifier) => identifier.span,
        MacroNode::Annotation(annotation) => annotation.span,
        MacroNode::ClassMember(member) => member.span,
        MacroNode::InterfaceMember(member) => member.span,
        MacroNode::Parameter(parameter) => parameter.span,
    }
}

fn empty_semantic_type(kind: &str) -> SemanticTypeValue {
    let static_kind: &'static str = match kind {
        "Class" => "Class",
        "Keyword" => "Keyword",
        "Literal" => "Literal",
        "Function" => "Function",
        "Union" => "Union",
        "Intersection" => "Intersection",
        "Tuple" => "Tuple",
        "Enum" => "Enum",
        "Interface" => "Interface",
        _ => "Keyword",
    };
    SemanticTypeValue {
        kind: static_kind,
        display: kind.to_owned(),
        data: std::rc::Rc::new(std::cell::RefCell::new(SemanticTypeData::default())),
    }
}

/// Maps a macro-level severity number onto the compiler severity.
///
/// `std/ast` declares `DiagnosticSeverity` with `Info = 0`,
/// `Error = 1` and `Warning = 2`; unknown numbers are treated as errors
/// because an unrecognized severity must never silently downgrade a failure.
fn macro_diagnostic_severity(severity: u8) -> DiagnosticSeverity {
    match severity {
        0 => DiagnosticSeverity::Info,
        2 => DiagnosticSeverity::Warning,
        _ => DiagnosticSeverity::Error,
    }
}

fn enum_variant_number(value: &MacroValue) -> u8 {
    match value {
        MacroValue::Float(number) => *number as u8,
        MacroValue::String(text) => match text.rsplit('.').next().unwrap_or(text) {
            "Info" => 0,
            "Error" | "Public" | "Let" | "Positive" | "Increment" | "Assign" | "This" => 1,
            "Warning" | "Protected" | "Const" | "Negation" | "Decrement" => 2,
            "Private" | "LogicalNot" => 3,
            _ => 0,
        },
        MacroValue::Opaque(text) => enum_variant_number(&MacroValue::String(text.clone())),
        _ => 1,
    }
}

fn std_numeric_enum_member(enum_name: &str, member_name: &str) -> Option<i64> {
    let members: &[&str] = match enum_name {
        "EvaluationTarget" => &["CompileTime", "Runtime"],
        "PlatformTarget" => &[
            "Windows",
            "MacOS",
            "Linux",
            "Android",
            "IOS",
            "HarmonyOS",
            "OpenHarmony",
            "FreeBSD",
        ],
        "ArchitectureTarget" => &["X64", "ARM64", "X86", "ARM", "RISCV64", "WASM32", "WASM64"],
        _ => return None,
    };
    members
        .iter()
        .position(|candidate| *candidate == member_name)
        .map(|index| index as i64)
}

fn enum_variant_name(value: &MacroValue) -> Option<String> {
    match value {
        MacroValue::String(text) => Some(text.rsplit('.').next().unwrap_or(text).to_owned()),
        MacroValue::Opaque(text) => Some(text.rsplit('.').next().unwrap_or(text).to_owned()),
        _ => None,
    }
}

fn ast_factory_category(node: &str) -> &'static str {
    match node {
        "Identifier" | "QualifiedName" => "Identifier",
        "Annotation" => "Annotation",
        "Parameter" => "Parameter",
        "ClassDeclaration"
        | "InterfaceDeclaration"
        | "EnumDeclaration"
        | "TypeDeclaration"
        | "FunctionDeclaration"
        | "NamespaceDeclaration"
        | "ImportDeclaration"
        | "ExportDeclaration"
        | "ExportDefaultDeclaration" => "Declaration",
        "BlockStatement"
        | "VariableStatement"
        | "TypeStatement"
        | "ReturnStatement"
        | "BreakStatement"
        | "ContinueStatement"
        | "IfStatement"
        | "WhileStatement"
        | "DoWhileStatement"
        | "ForStatement"
        | "ForInStatement"
        | "ForOfStatement"
        | "TryStatement"
        | "ExpressionStatement" => "Statement",
        "IntLiteral"
        | "StringLiteral"
        | "BooleanLiteral"
        | "FloatLiteral"
        | "NullLiteral"
        | "UndefinedLiteral"
        | "ArrayLiteral"
        | "TemplateLiteral"
        | "SpreadExpression"
        | "CallExpression"
        | "MemberExpression"
        | "IndexExpression"
        | "BinaryExpression"
        | "UnaryExpression"
        | "UpdateExpression"
        | "AssignmentExpression"
        | "ConditionalExpression"
        | "InstanceOfExpression"
        | "AsExpression"
        | "ArrowFunctionExpression" => "Expression",
        "TypeReference" | "ArrayType" | "UnionType" | "IntersectionType" | "TupleType"
        | "LiteralType" | "KeywordType" => "TypeNode",
        "IdentifierPattern"
        | "WildcardPattern"
        | "LiteralPattern"
        | "FloatConstantPattern"
        | "TypePattern"
        | "OrPattern"
        | "ArrayPattern"
        | "EnumPattern" => "Pattern",
        "AnnotationDeclaration" | "DeclareGlobalDeclaration" => "Declaration",
        "ClassFieldDeclaration"
        | "ClassMethodDeclaration"
        | "ClassGetterDeclaration"
        | "ClassSetterDeclaration"
        | "ClassConstructorDeclaration"
        | "StaticBlockDeclaration" => "ClassMember",
        "InterfaceFieldDeclaration"
        | "InterfaceMethodDeclaration"
        | "InterfaceGetterDeclaration"
        | "InterfaceSetterDeclaration"
        | "InterfaceCallSignature"
        | "InterfaceConstructSignature" => "InterfaceMember",
        "GeneratorFunctionExpression"
        | "MatchExpression"
        | "AwaitExpression"
        | "YieldExpression"
        | "ImportExpression"
        | "QuoteExpression" => "Expression",
        "TypeQuery" | "IndexedAccessType" | "InferType" | "TypeMatch" | "ConditionalType"
        | "ParenthesizedType" => "TypeNode",
        "MatchArm" | "TypeMatchArm" => "Node",
        _ => "Node",
    }
}

fn ast_factory_source_arg(
    arguments: &[MacroValue],
    index: usize,
    span: Span,
) -> MacroResult<String> {
    let value = arguments.get(index).ok_or_else(|| {
        MacroError::new(
            span,
            "macro-argument-type",
            format!("missing factory argument #{}", index + 1),
        )
    })?;
    macro_value_source(value, span)
}

fn macro_value_source(value: &MacroValue, span: Span) -> MacroResult<String> {
    Ok(match value {
        MacroValue::String(text) => format!("{:?}", text),
        MacroValue::UnpairedString(_) => return Err(unpaired_string_error(span, "AST factory")),
        MacroValue::Float(number) => format_number(*number),
        MacroValue::Int(value) => value.to_string(),
        MacroValue::Boolean(value) => value.to_string(),
        MacroValue::Null => "null".to_owned(),
        MacroValue::Undefined | MacroValue::Void => "undefined".to_owned(),
        MacroValue::Node(node) => node_to_source(node),
        MacroValue::Array(values) => {
            let mut items = Vec::new();
            for value in values.snapshot().iter() {
                items.push(macro_value_source(value, span)?);
            }
            format!("[{}]", items.join(", "))
        }
        other => enum_variant_name(other).unwrap_or_else(|| other.type_description().to_owned()),
    })
}

fn synthesize_ast_factory_source(
    node: &str,
    args: &[MacroValue],
    span: Span,
) -> MacroResult<String> {
    let a = |i: usize| ast_factory_source_arg(args, i, span);
    let opt = |i: usize| -> MacroResult<Option<String>> {
        match args.get(i) {
            None | Some(MacroValue::Undefined) | Some(MacroValue::Null) => Ok(None),
            _ => a(i).map(Some),
        }
    };
    let boolean = |i: usize| args.get(i).is_some_and(truthy);
    let id = |i: usize| match args.get(i) {
        Some(MacroValue::String(s)) => Ok(s.clone()),
        _ => a(i),
    };
    let ok = |source: String| Ok(source);
    let array_sources = |i: usize| -> Vec<String> {
        match args.get(i) {
            Some(MacroValue::Array(list)) => list
                .snapshot()
                .iter()
                .filter_map(|value| match value {
                    MacroValue::Node(node) => Some(node_to_source(node)),
                    MacroValue::String(text) => Some(text.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    };
    let parameters = |i: usize| -> String { array_sources(i).join(", ") };
    match node {
        "QualifiedName" => ok(format!("{}::{}", a(0)?, a(1)?)),
        "Interpolation" => ok(format!("${}{}", if boolean(1) { "..." } else { "" }, a(0)?)),
        "Annotation" => {
            let mut source = format!("@{}", a(0)?);
            if let Some(list) = opt(1)? {
                source.push_str(&list);
            }
            ok(source)
        }
        "Parameter" => {
            let mut source = String::new();
            if args
                .get(3)
                .is_some_and(|value| !matches!(value, MacroValue::Undefined))
            {
                if let Some(modifier) = enum_variant_name(&args[3]) {
                    source.push_str(&modifier.to_lowercase());
                    source.push(' ');
                }
            }
            let pattern = opt(2)?;
            let pattern_text = a(0)?;
            source.push_str(&pattern.map_or(pattern_text.clone(), |p| {
                format!("{} = {}", pattern_text, p)
            }));
            if let Some(ty) = opt(1)? {
                source.push_str(&format!(": {}", ty));
            }
            ok(source)
        }
        "TypeParameter" => {
            let mut source = a(0)?;
            if let Some(c) = opt(1)? {
                source.push_str(&format!(" extends {}", c));
            }
            if let Some(d) = opt(2)? {
                source.push_str(&format!(" = {}", d));
            }
            ok(source)
        }
        "ClassDeclaration" => {
            let mut source = String::from("class ");
            source.push_str(&id(0)?);
            if let Some(tp) = opt(2)? {
                source.push_str(&tp);
            }
            source.push_str(" { ");
            if let Some(m) = opt(1)? {
                source.push_str(m.trim_matches(|c| c == '[' || c == ']'));
            }
            source.push_str(" }");
            ok(source)
        }
        "InterfaceDeclaration" => {
            let mut source = format!("interface {} ", id(0)?);
            if let Some(tp) = opt(2)? {
                source.push_str(&tp);
                source.push(' ');
            }
            source.push_str("{ ");
            if let Some(m) = opt(1)? {
                source.push_str(m.trim_matches(|c| c == '[' || c == ']'));
            }
            source.push_str(" }");
            ok(source)
        }
        "EnumDeclaration" => ok(format!(
            "enum {} {{ {} }}",
            id(0)?,
            opt(1)?.map_or_else(Default::default, |m| m
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "EnumMember" => ok(format!(
            "{}{}",
            id(0)?,
            opt(2)?.map_or_else(Default::default, |v| format!(" = {}", v))
        )),
        "TypeDeclaration" | "TypeStatement" => ok(format!(
            "type {} = {}",
            id(0)?,
            if node == "TypeDeclaration" {
                a(1)?
                    .trim_matches(|c| c == '{' || c == '}')
                    .trim()
                    .to_owned()
            } else {
                a(1)?
            }
        )),
        "FunctionDeclaration" => {
            let mut source = String::new();
            if boolean(4) {
                source.push_str("async ");
            }
            source.push_str("function ");
            if let Some(name) = opt(0)? {
                source.push_str(&if matches!(args.first(), Some(MacroValue::String(_))) {
                    id(0)?
                } else {
                    name
                });
            }
            if let Some(tp) = opt(3)? {
                source.push_str(&tp);
            }
            source.push('(');
            if let Some(p) = args.get(1).and_then(|v| v.as_array()) {
                let mut ps = Vec::new();
                for v in p.snapshot().iter() {
                    ps.push(macro_value_source(v, span)?);
                }
                source.push_str(&ps.join(", "));
            }
            source.push(')');
            if let Some(r) = opt(4)? {
                source.push_str(&format!(": {}", r));
            }
            source.push(' ');
            source.push_str(&opt(2)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "MacroDeclaration" => {
            let mut source = String::from("macro ");
            source.push_str(&id(0)?);
            if let Some(tp) = opt(3)? {
                source.push_str(&tp);
            }
            source.push('(');
            if let Some(p) = args.get(1).and_then(|v| v.as_array()) {
                let mut ps = Vec::new();
                for v in p.snapshot().iter() {
                    ps.push(macro_value_source(v, span)?);
                }
                source.push_str(&ps.join(", "));
            }
            source.push(')');
            source.push(' ');
            source.push_str(&opt(2)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "NamespaceDeclaration" => ok(format!(
            "namespace {} {{ {} }}",
            id(0)?,
            opt(1)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "ImportDeclaration" => {
            let mut source = String::from("import ");
            if boolean(4) {
                source.push_str("type ");
            }
            if let Some(d) = opt(2)? {
                source.push_str(&d);
                source.push_str(", ");
            }
            if let Some(n) = opt(3)? {
                source.push_str(&format!("* as {} ", n));
            }
            if let Some(s) = opt(1)? {
                source.push_str(&s);
            }
            source.push_str(" from ");
            source.push_str(&a(0)?);
            ok(source)
        }
        "ImportSpecifier" => {
            let imported = a(0)?;
            ok(format!(
                "{}{}",
                opt(1)?.map_or(format!("{} as {}", imported, "{local}"), |l| format!(
                    "{} as {}",
                    imported, l
                )),
                if boolean(2) { " type" } else { "" }
            )
            .replace("{local}", &opt(1)?.unwrap_or_default()))
        }
        "ExportDeclaration" => {
            let mut source = String::from("export ");
            if boolean(1) {
                source.push_str("type ");
            }
            if boolean(2) {
                source.push('*');
            } else if let Some(s) = opt(0)? {
                source.push_str(&s);
            }
            if let Some(f) = opt(3)? {
                source.push_str(&format!(" from {}", f));
            }
            ok(source)
        }
        "ExportSpecifier" => ok(format!(
            "{}{}{}",
            a(0)?,
            opt(1)?.map_or_else(Default::default, |e| format!(" as {}", e)),
            if boolean(2) { " type" } else { "" }
        )),
        "ExportDefaultDeclaration" => ok(format!("export default {}", a(0)?)),
        "BlockStatement" => ok(format!(
            "{{ {} }}",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "VariableStatement" => {
            let kind = args
                .first()
                .and_then(enum_variant_name)
                .unwrap_or_else(|| "let".to_owned())
                .to_lowercase();
            let mut source = format!("{} {}", kind, a(1)?);
            if let Some(t) = opt(2)? {
                source.push_str(&format!(": {}", t));
            }
            if let Some(i) = opt(3)? {
                source.push_str(&format!(" = {}", i));
            }
            ok(source)
        }
        "IfStatement" => ok(format!(
            "if ({}) {} {}",
            a(0)?,
            a(1)?,
            opt(2)?.map_or_else(Default::default, |e| format!("else {}", e))
        )),
        "WhileStatement" => ok(format!("while ({}) {}", a(0)?, a(1)?)),
        "DoWhileStatement" => ok(format!("do {} while ({})", a(1)?, a(0)?)),
        "ForStatement" => {
            let init = match args.first() {
                None | Some(MacroValue::Undefined) | Some(MacroValue::Null) => String::new(),
                Some(_) => a(0)?,
            };
            ok(format!(
                "for ({}; {}; {}) {}",
                init,
                opt(1)?.unwrap_or_default(),
                opt(2)?.unwrap_or_default(),
                a(3)?
            ))
        }
        "ForInStatement" => ok(format!("for (const {} in {}) {}", a(0)?, a(1)?, a(2)?)),
        "ForOfStatement" => ok(format!(
            "for {}(const {} of {}) {}",
            if boolean(3) { "await " } else { "" },
            a(0)?,
            a(1)?,
            a(2)?
        )),
        "ReturnStatement" => ok(format!(
            "return{}",
            opt(0)?.map_or_else(Default::default, |v| format!(" {}", v))
        )),
        "BreakStatement" => ok(format!(
            "break{}",
            opt(0)?.map_or_else(Default::default, |v| format!(" {}", v))
        )),
        "ContinueStatement" => ok(format!(
            "continue{}",
            opt(0)?.map_or_else(Default::default, |v| format!(" {}", v))
        )),
        "TryStatement" => ok(format!(
            "try {} {} {}",
            a(0)?,
            opt(1)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned()),
            opt(2)?.map_or_else(Default::default, |f| format!("finally {}", f))
        )),
        "CatchClause" => ok(format!(
            "catch{} {}",
            opt(0)?.map_or_else(Default::default, |p| format!(" ({})", p)),
            opt(2)?.unwrap_or_else(|| "{ }".to_owned())
        )),
        "ExpressionStatement" => ok(format!("{};", a(0)?)),
        "IntLiteral" => ok(match args.first() {
            Some(MacroValue::Int(n)) => n.to_string(),
            _ => a(0)?,
        }),
        "FloatLiteral" => ok(match args.first() {
            Some(MacroValue::Float(n)) => format_number(*n),
            _ => a(0)?,
        }),
        "StringLiteral" => ok(a(0)?),
        "BooleanLiteral" => ok(a(0)?),
        "RegExpLiteral" => {
            let pattern = match args.first() {
                Some(MacroValue::String(s)) => s.clone(),
                _ => String::new(),
            };
            let flags = match args.get(1) {
                Some(MacroValue::String(s)) => s.clone(),
                _ => String::new(),
            };
            ok(format!("/{}/{}", pattern, flags))
        }
        "NullLiteral" => ok("null".to_owned()),
        "UndefinedLiteral" => ok("undefined".to_owned()),
        "ArrayLiteral" => ok(format!(
            "[{}]",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "TemplateLiteral" => {
            let quasis = match args.first().and_then(|v| v.as_array()) {
                Some(list) => list
                    .snapshot()
                    .iter()
                    .filter_map(|v| match v {
                        MacroValue::String(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
                None => Vec::new(),
            };
            let interps = match args.get(1) {
                Some(MacroValue::Array(list)) => list
                    .snapshot()
                    .iter()
                    .filter_map(|v| {
                        if let MacroValue::Node(n) = v {
                            Some(node_to_source(n))
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<String>>(),
                _ => Vec::new(),
            };
            let mut source = String::from("`");
            for (i, q) in quasis.iter().enumerate() {
                source.push_str(q);
                if let Some(e) = interps.get(i) {
                    source.push_str("${");
                    source.push_str(e);
                    source.push('}');
                }
            }
            source.push('`');
            ok(source)
        }
        "SpreadExpression" => ok(format!("...{}", a(0)?)),
        "ThisExpression" => ok("this".to_owned()),
        "SuperExpression" => ok("super".to_owned()),
        "ParenthesizedExpression" => ok(format!("({})", a(0)?)),
        "UnaryExpression" => {
            let op = match args.first().and_then(enum_variant_name).as_deref() {
                Some("Positive") => "+",
                Some("Negation") => "-",
                Some("LogicalNot") => "!",
                Some("BitwiseNot") => "~",
                _ => "~",
            };
            ok(format!("{}{}", op, a(1)?))
        }
        "UpdateExpression" => {
            let op = if enum_variant_name(args.first().unwrap_or(&MacroValue::Undefined)).as_deref()
                == Some("Decrement")
            {
                "--"
            } else {
                "++"
            };
            ok(if boolean(2) {
                format!("{}{}", op, a(1)?)
            } else {
                format!("{}{}", a(1)?, op)
            })
        }
        "BinaryExpression" => {
            let op = match args.get(1).and_then(enum_variant_name).as_deref() {
                Some("Add") => "+",
                Some("Subtract") => "-",
                Some("Multiply") => "*",
                Some("Divide") => "/",
                Some("Remainder") => "%",
                Some("Exponent") => "**",
                Some("Equal") | Some("NotEqual") => {
                    if args.get(3).is_some_and(truthy) {
                        if enum_variant_name(&args[1]).as_deref() == Some("Equal") {
                            "==="
                        } else {
                            "!=="
                        }
                    } else if enum_variant_name(&args[1]).as_deref() == Some("Equal") {
                        "=="
                    } else {
                        "!="
                    }
                }
                Some("Less") => "<",
                Some("LessEqual") => "<=",
                Some("Greater") => ">",
                Some("GreaterEqual") => ">=",
                Some("LogicalAnd") => "&&",
                Some("LogicalOr") => "||",
                Some("NullishCoalescing") => "??",
                _ => "+",
            };
            ok(format!("{} {} {}", a(0)?, op, a(2)?))
        }
        "AssignmentExpression" => {
            let op = match args.get(1).and_then(enum_variant_name).as_deref() {
                Some("AddAssign") => "+=",
                Some("SubtractAssign") => "-=",
                _ => "=",
            };
            ok(format!("{} {} {}", a(0)?, op, a(2)?))
        }
        "ConditionalExpression" => ok(format!("{} ? {} : {}", a(0)?, a(1)?, a(2)?)),
        "InstanceOfExpression" => ok(format!("{} instanceof {}", a(0)?, a(1)?)),
        "AsExpression" => ok(format!("{} as {}", a(0)?, a(1)?)),
        "MemberExpression" => ok(format!(
            "{}{}{}",
            a(0)?,
            if boolean(2) { "?." } else { "." },
            a(1)?
        )),
        "IndexExpression" => ok(format!(
            "{}{}[{}]",
            a(0)?,
            if boolean(2) { "?." } else { "" },
            a(1)?
        )),
        "CallExpression" => ok(format!(
            "{}({})",
            a(0)?,
            opt(1)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "ArrowFunctionExpression" => {
            let mut ps = Vec::new();
            if let Some(MacroValue::Array(list)) = args.first() {
                for p in list.snapshot().iter() {
                    ps.push(macro_value_source(p, span)?);
                }
            }
            let body = opt(1)?.unwrap_or_else(|| "{}".to_owned());
            ok(format!(
                "{}({}) => {}",
                if boolean(3) { "async " } else { "" },
                ps.join(", "),
                body
            ))
        }
        "TypeReference" => {
            let mut source = match args.first() {
                Some(MacroValue::String(name)) => name.clone(),
                _ => a(0)?,
            };
            if let Some(ta) = opt(1)? {
                source.push_str(&ta);
            }
            ok(source)
        }
        "UnionType" => ok(format!(
            "({})",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "IntersectionType" => ok(format!(
            "({})",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "ArrayType" => ok(format!(
            "{}{}",
            if boolean(1) { "readonly " } else { "" },
            match a(0)? {
                s if s.ends_with(')') => s,
                s => format!("({})", s),
            }
        ) + "[]"),
        "TupleType" => ok(format!(
            "{}[{}{}]",
            if boolean(1) { "readonly " } else { "" },
            "",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "TupleElement" => ok(format!(
            "{}{}{}",
            if boolean(2) { "..." } else { "" },
            a(0)?,
            if boolean(1) { "?" } else { "" }
        )),
        "LiteralType" => ok(a(0)?),
        "KeywordType" => {
            let kind = args
                .first()
                .and_then(enum_variant_name)
                .unwrap_or_else(|| "unknown".to_owned());
            ok(match kind.as_str() {
                "Unknown" => "unknown",
                "Never" => "never",
                "Void" => "void",
                "This" => "this",
                _ => "unknown",
            }
            .to_owned())
        }
        "IdentifierPattern" => ok(format!(
            "{}{}",
            if boolean(1) { "mut " } else { "" },
            id(0)?
        )),
        "WildcardPattern" => ok("_".to_owned()),
        "LiteralPattern" => ok(a(0)?),
        "FloatConstantPattern" => ok(match args.first().and_then(enum_variant_name).as_deref() {
            Some("NaN") => "NaN",
            Some("Infinity") => "Infinity",
            Some("NegativeInfinity") => "-Infinity",
            _ => "NaN",
        }
        .to_owned()),
        "TypePattern" => {
            let mut source = if boolean(2) {
                "mut ".to_owned()
            } else {
                String::new()
            };
            if let Some(id) = opt(1)? {
                source.push_str(&format!("{}: ", id));
            }
            let _ = a(0);
            source.push_str(&a(0)?);
            ok(source)
        }
        "OrPattern" => ok(format!(
            "|{}",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "ArrayPattern" => ok(format!(
            "[{}]",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "EnumPattern" => {
            let mut source = a(0)?;
            if let Some(p) = opt(1)? {
                source.push_str(&format!(
                    "({})",
                    p.trim_matches(|c| c == '[' || c == ']').to_owned()
                ));
            }
            ok(source)
        }
        "AnnotationDeclaration" => {
            let mut source = String::new();
            for annotation in array_sources(2) {
                source.push_str(&annotation);
                source.push(' ');
            }
            source.push_str("annotation ");
            source.push_str(&id(0)?);
            if let Some(list) = opt(1)? {
                source.push_str(list.trim_matches(|c| c == '[' || c == ']'));
            }
            source.push_str(" { }");
            ok(source)
        }
        "DeclareGlobalDeclaration" => {
            let mut source = String::from("declare global { ");
            for statement in array_sources(0) {
                source.push_str(&statement);
                source.push(' ');
            }
            source.push('}');
            ok(source)
        }
        "ClassFieldDeclaration" => {
            let mut source = id(0)?;
            if let Some(type_node) = opt(1)? {
                source.push_str(&format!(": {type_node}"));
            }
            if let Some(initializer) = opt(2)? {
                source.push_str(&format!(" = {initializer}"));
            }
            ok(source)
        }
        "ClassMethodDeclaration" => {
            let mut source = id(0)?;
            source.push('(');
            source.push_str(&parameters(1));
            source.push(')');
            if let Some(return_type) = opt(3)? {
                source.push_str(&format!(": {return_type}"));
            }
            source.push(' ');
            source.push_str(&opt(2)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "ClassGetterDeclaration" => {
            let mut source = format!("get {}", id(0)?);
            if let Some(return_type) = opt(2)? {
                source.push_str(&format!("(): {return_type}"));
            }
            source.push(' ');
            source.push_str(&opt(1)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "ClassSetterDeclaration" => {
            let mut source = format!("set {}", id(0)?);
            source.push('(');
            source.push_str(&parameters(1));
            source.push(')');
            source.push(' ');
            source.push_str(&opt(2)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "ClassConstructorDeclaration" => {
            let mut source = String::from("constructor(");
            source.push_str(&parameters(0));
            source.push(')');
            source.push(' ');
            source.push_str(&opt(1)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "StaticBlockDeclaration" => ok(format!(
            "static {}",
            opt(0)?.unwrap_or_else(|| "{ }".to_owned())
        )),
        "InterfaceFieldDeclaration" => ok(format!("{}: {}", id(0)?, a(1)?)),
        "InterfaceMethodDeclaration" => {
            let mut source = id(0)?;
            source.push('(');
            source.push_str(&parameters(1));
            source.push(')');
            if let Some(return_type) = opt(2)? {
                source.push_str(&format!(": {return_type}"));
            }
            ok(source)
        }
        "InterfaceGetterDeclaration" => {
            let mut source = format!("get {}", id(0)?);
            if let Some(return_type) = opt(1)? {
                source.push_str(&format!("(): {return_type}"));
            }
            ok(source)
        }
        "InterfaceSetterDeclaration" => {
            let mut source = format!("set {}", id(0)?);
            source.push('(');
            source.push_str(&parameters(1));
            source.push(')');
            ok(source)
        }
        "InterfaceCallSignature" => {
            let mut source = String::from("(");
            source.push_str(&parameters(0));
            source.push(')');
            if let Some(return_type) = opt(1)? {
                source.push_str(&format!(": {return_type}"));
            }
            ok(source)
        }
        "InterfaceConstructSignature" => {
            let mut source = String::from("new (");
            source.push_str(&parameters(0));
            source.push(')');
            if let Some(return_type) = opt(1)? {
                source.push_str(&format!(": {return_type}"));
            }
            ok(source)
        }
        "GeneratorFunctionExpression" => {
            let mut source = String::new();
            if boolean(3) {
                source.push_str("async ");
            }
            source.push_str("function*");
            if let Some(type_parameters) = opt(2)? {
                if !type_parameters
                    .trim_matches(|c| c == '[' || c == ']')
                    .is_empty()
                {
                    source.push_str(&type_parameters);
                }
            }
            source.push('(');
            source.push_str(&parameters(0));
            source.push(')');
            source.push(' ');
            source.push_str(&opt(1)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "MatchExpression" => {
            let mut source = format!("match ({}) {{ ", a(0)?);
            source.push_str(&array_sources(1).join(", "));
            source.push_str(" }");
            ok(source)
        }
        "MatchArm" => {
            let mut source = a(0)?;
            if let Some(guard) = opt(2)? {
                source.push_str(&format!(" if {guard}"));
            }
            source.push_str(" => ");
            source.push_str(&a(1)?);
            ok(source)
        }
        "AwaitExpression" => ok(format!("await {}", a(0)?)),
        "YieldExpression" => {
            let mut source = String::from("yield");
            if boolean(1) {
                source.push('*');
            }
            if let Some(value) = opt(0)? {
                source.push(' ');
                source.push_str(&value);
            }
            ok(source)
        }
        "ImportExpression" => ok(format!("import({})", a(0)?)),
        "QuoteExpression" => ok(format!("quote {{ {} }}", a(0)?)),
        "TypeQuery" => ok(format!("typeof {}", id(0)?)),
        "IndexedAccessType" => ok(format!("{}[{}]", a(0)?, a(1)?)),
        "InferType" => {
            let mut source = format!("infer {}", id(0)?);
            if let Some(constraint) = opt(1)? {
                source.push_str(&format!(" extends {constraint}"));
            }
            ok(source)
        }
        "TypeMatch" => {
            let mut source = format!("match ({}) {{ ", a(0)?);
            source.push_str(&array_sources(1).join(", "));
            source.push_str(" }");
            ok(source)
        }
        "TypeMatchArm" => {
            let mut source = a(0)?;
            if let Some(guard) = opt(2)? {
                source.push_str(&format!(" if {guard}"));
            }
            source.push_str(" => ");
            source.push_str(&a(1)?);
            ok(source)
        }
        "ConditionalType" => ok(format!(
            "{} extends {} ? {} : {}",
            a(0)?,
            a(1)?,
            a(2)?,
            a(3)?
        )),
        "ParenthesizedType" => ok(format!("({})", a(0)?)),
        _ => Err(MacroError::new(
            span,
            "macro-unsupported",
            format!("unknown AST factory `{node}.create`"),
        )),
    }
}

fn node_to_source(node: &MacroNode) -> String {
    match node {
        MacroNode::Identifier(identifier) => identifier.name.clone(),
        MacroNode::SourceFile(file) => file
            .statements
            .iter()
            .map(|statement| node_to_source(&MacroNode::Statement(Box::new(statement.clone()))))
            .collect::<Vec<_>>()
            .join("\n"),
        MacroNode::Type(type_node) => type_node_to_source(type_node),
        MacroNode::Pattern(pattern) => pattern_to_source(pattern),
        MacroNode::Annotation(annotation) => format!(
            "@{}",
            expression_to_source(&Expression {
                span: annotation.span,
                kind: ExpressionKind::Identifier(
                    annotation
                        .name
                        .segments
                        .last()
                        .cloned()
                        .unwrap_or_else(|| Identifier::new(annotation.span, ""))
                )
            })
        ),
        MacroNode::Parameter(parameter) => parameter_to_source(parameter),
        MacroNode::ClassMember(member) => class_member_to_source(member),
        MacroNode::InterfaceMember(member) => interface_member_to_source(member),
        MacroNode::Import(import) => format!("import \"{}\"", import.source.value),
        MacroNode::Statement(statement) => statement_to_source(statement),
        MacroNode::Expression(expression) => expression_to_source(expression),
    }
}

fn literal_to_source(literal: &ExpressionKind) -> Option<String> {
    Some(match literal {
        ExpressionKind::IntLiteral(text) => text.clone(),
        ExpressionKind::FloatLiteral(text) => text.clone(),
        ExpressionKind::StringLiteral(text) => format!("{:?}", text.value),
        ExpressionKind::BooleanLiteral(value) => value.to_string(),
        ExpressionKind::NullLiteral => "null".to_owned(),
        ExpressionKind::UndefinedLiteral => "undefined".to_owned(),
        _ => return None,
    })
}

/// Records an in-place array mutation so it can be written back onto the
/// node that owns the array once the macro finishes.
fn register_array_mutation(
    mutations: &std::rc::Rc<std::cell::RefCell<Vec<ArrayMutation>>>,
    container: &MacroNode,
    property: &str,
    value: &MacroValue,
) {
    let MacroValue::Array(array) = value else {
        return;
    };
    if !matches!(
        property,
        "statements" | "members" | "parameters" | "arguments"
    ) {
        return;
    }
    mutations.borrow_mut().push(ArrayMutation {
        container: node_to_source(container),
        property: property.to_owned(),
        array: array.clone(),
    });
}

fn take_array_mutations(mutations: &mut Vec<ArrayMutation>, container: &str) -> Vec<ArrayMutation> {
    let matching = mutations
        .iter()
        .filter(|mutation| mutation.container == container)
        .cloned()
        .collect();
    mutations.retain(|mutation| mutation.container != container);
    matching
}

fn collect_statements(array: &EvalArray<MacroValue>) -> Vec<Statement> {
    array
        .snapshot()
        .iter()
        .filter_map(|value| match value {
            MacroValue::Node(MacroNode::Statement(statement)) => Some((**statement).clone()),
            _ => None,
        })
        .collect()
}

fn collect_class_members(array: &EvalArray<MacroValue>) -> Vec<ClassMember> {
    array
        .snapshot()
        .iter()
        .filter_map(|value| match value {
            MacroValue::Node(MacroNode::ClassMember(member)) => Some(member.clone()),
            _ => None,
        })
        .collect()
}

fn collect_parameters(array: &EvalArray<MacroValue>) -> Vec<Parameter> {
    array
        .snapshot()
        .iter()
        .filter_map(|value| match value {
            MacroValue::Node(MacroNode::Parameter(parameter)) => Some(parameter.clone()),
            _ => None,
        })
        .collect()
}

fn collect_call_arguments(array: &EvalArray<MacroValue>) -> Vec<CallArgument> {
    array
        .snapshot()
        .iter()
        .filter_map(|value| match value {
            MacroValue::Node(MacroNode::Expression(expression)) => {
                Some(CallArgument::Expression((**expression).clone()))
            }
            _ => None,
        })
        .collect()
}

/// Writes every pending in-place array mutation back onto `node`.
fn apply_array_mutations_to_node(node: &mut MacroNode, mutations: &mut Vec<ArrayMutation>) {
    match node {
        MacroNode::Statement(statement) => apply_array_mutations_to_statement(statement, mutations),
        MacroNode::ClassMember(member) => apply_array_mutations_to_class_member(member, mutations),
        MacroNode::Expression(expression) => {
            apply_array_mutations_to_expression(expression, mutations)
        }
        _ => {}
    }
}

fn apply_array_mutations_to_statement(
    statement: &mut Statement,
    mutations: &mut Vec<ArrayMutation>,
) {
    let container = statement_to_source(statement);
    for mutation in take_array_mutations(mutations, &container) {
        match (&mut statement.kind, mutation.property.as_str()) {
            (StatementKind::Block(block), "statements") => {
                block.statements = collect_statements(&mutation.array);
            }
            (StatementKind::Class(class), "members") => {
                class.members = collect_class_members(&mutation.array);
            }
            (StatementKind::Function(function), "parameters") => {
                function.parameters = collect_parameters(&mutation.array);
            }
            _ => {}
        }
    }
    match &mut statement.kind {
        StatementKind::Block(block) => {
            for child in &mut block.statements {
                apply_array_mutations_to_statement(child, mutations);
            }
        }
        StatementKind::Class(class) => {
            for member in &mut class.members {
                apply_array_mutations_to_class_member(member, mutations);
            }
        }
        StatementKind::Function(function) => {
            apply_array_mutations_to_block(&mut function.body, mutations);
        }
        StatementKind::Macro(macro_declaration) => {
            apply_array_mutations_to_block(&mut macro_declaration.body, mutations);
        }
        StatementKind::Expression(expression) => {
            apply_array_mutations_to_expression(&mut expression.expression, mutations);
        }
        _ => {}
    }
}

fn apply_array_mutations_to_block(block: &mut BlockStatement, mutations: &mut Vec<ArrayMutation>) {
    let container = statement_to_source(&Statement {
        span: block.span,
        kind: StatementKind::Block(block.clone()),
    });
    for mutation in take_array_mutations(mutations, &container) {
        if mutation.property == "statements" {
            block.statements = collect_statements(&mutation.array);
        }
    }
    for child in &mut block.statements {
        apply_array_mutations_to_statement(child, mutations);
    }
}

fn apply_array_mutations_to_class_member(
    member: &mut ClassMember,
    mutations: &mut Vec<ArrayMutation>,
) {
    let container = node_to_source(&MacroNode::ClassMember(member.clone()));
    for mutation in take_array_mutations(mutations, &container) {
        if mutation.property == "parameters" {
            if let ClassMemberKind::Method(method) = &mut member.kind {
                method.parameters = collect_parameters(&mutation.array);
            }
        }
    }
    if let ClassMemberKind::Method(method) = &mut member.kind {
        apply_array_mutations_to_block(&mut method.body, mutations);
    }
}

fn apply_array_mutations_to_expression(
    expression: &mut Expression,
    mutations: &mut Vec<ArrayMutation>,
) {
    let container = expression_to_source(expression);
    for mutation in take_array_mutations(mutations, &container) {
        if mutation.property == "arguments" {
            if let ExpressionKind::Call { arguments, .. } = &mut expression.kind {
                *arguments = collect_call_arguments(&mutation.array);
            }
        }
    }
}

fn statement_to_source(statement: &Statement) -> String {
    match &statement.kind {
        StatementKind::Expression(expr) => format!("{};", expression_to_source(&expr.expression)),
        StatementKind::Return(ret) => format!(
            "return{};",
            ret.argument
                .as_ref()
                .map_or_else(Default::default, |value| format!(
                    " {}",
                    expression_to_source(value)
                ))
        ),
        StatementKind::Block(block) => format!(
            "{{ {} }}",
            block
                .statements
                .iter()
                .map(statement_to_source)
                .collect::<Vec<_>>()
                .join(" ")
        ),
        StatementKind::Function(function) => format!(
            "{}function {}({}) {{ {} }}",
            if function.is_async { "async " } else { "" },
            function.name.name,
            function
                .parameters
                .iter()
                .map(parameter_to_source)
                .collect::<Vec<_>>()
                .join(", "),
            function
                .body
                .statements
                .iter()
                .map(statement_to_source)
                .collect::<Vec<_>>()
                .join(" ")
        ),
        StatementKind::Macro(macro_declaration) => {
            let mut source = String::new();
            if macro_declaration.is_async {
                source.push_str("async ");
            }
            source.push_str("macro ");
            source.push_str(&macro_declaration.name.name);
            if !macro_declaration.type_parameters.is_empty() {
                source.push('<');
                source.push_str(
                    &macro_declaration
                        .type_parameters
                        .iter()
                        .map(|parameter| {
                            let mut text = parameter.name.name.clone();
                            if let Some(constraint) = &parameter.constraint {
                                text.push_str(" extends ");
                                text.push_str(&type_node_to_source(constraint));
                            }
                            if let Some(default) = &parameter.default {
                                text.push_str(" = ");
                                text.push_str(&type_node_to_source(default));
                            }
                            text
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                source.push('>');
            }
            source.push('(');
            source.push_str(
                &macro_declaration
                    .parameters
                    .iter()
                    .map(parameter_to_source)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            source.push(')');
            if let Some(return_type) = &macro_declaration.return_type {
                source.push_str(": ");
                source.push_str(&type_node_to_source(return_type));
            }
            if !(macro_declaration.body.span.is_empty()
                && macro_declaration.body.statements.is_empty())
            {
                source.push_str(" { ");
                source.push_str(
                    &macro_declaration
                        .body
                        .statements
                        .iter()
                        .map(statement_to_source)
                        .collect::<Vec<_>>()
                        .join(" "),
                );
                source.push_str(" }");
            }
            source
        }
        StatementKind::Class(class) => format!(
            "{}class {} {{ {} }}",
            if class.is_abstract { "abstract " } else { "" },
            class.name.name,
            class
                .members
                .iter()
                .map(class_member_to_source)
                .collect::<Vec<_>>()
                .join(" ")
        ),
        StatementKind::Interface(interface) => format!(
            "interface {} {{ {} }}",
            interface.name.name,
            interface
                .members
                .iter()
                .map(interface_member_to_source)
                .collect::<Vec<_>>()
                .join(" ")
        ),
        StatementKind::Variable(variable) => {
            let keyword = if variable.kind == VariableKind::Const {
                "const"
            } else {
                "let"
            };
            let mut binding = String::new();
            if let Some(d) = variable.declarations.first() {
                if let Some(id) = d.pattern.as_identifier() {
                    binding.push_str(&id.name);
                }
                if let Some(t) = &d.type_node {
                    binding.push_str(": ");
                    binding.push_str(&type_node_to_source(t));
                }
                if let Some(i) = &d.initializer {
                    binding.push_str(" = ");
                    binding.push_str(&expression_to_source(i));
                }
            }
            format!("{} {}", keyword, binding)
        }
        StatementKind::Import(import) => {
            node_to_source(&MacroNode::Import(Box::new(import.clone())))
        }
        StatementKind::If(branch) => format!(
            "if ({}) {}",
            expression_to_source(&branch.condition),
            statement_to_source(&branch.then_branch)
        ),
        StatementKind::While(loop_statement) => format!(
            "while ({}) {}",
            expression_to_source(&loop_statement.condition),
            statement_to_source(&loop_statement.body)
        ),
        StatementKind::Empty => String::new(),
        _ => String::new(),
    }
}

fn parameter_to_source(parameter: &Parameter) -> String {
    let mut source = String::new();
    if parameter.is_rest {
        source.push_str("...");
    }
    source.push_str(&binding_pattern_to_source(&parameter.pattern));
    if parameter.optional {
        source.push('?');
    }
    if let Some(ty) = &parameter.type_node {
        source.push_str(&format!(": {}", type_node_to_source(ty)));
    }
    if let Some(default) = &parameter.default_value {
        source.push_str(&format!(" = {}", expression_to_source(default)));
    }
    source
}
fn binding_pattern_to_source(pattern: &BindingPattern) -> String {
    match pattern {
        BindingPattern::Identifier(id) => id.name.clone(),
        BindingPattern::Array(array) => format!(
            "[{}]",
            array
                .elements
                .iter()
                .map(|e| match e {
                    ArrayBindingElement::Binding { pattern, .. } =>
                        binding_pattern_to_source(pattern),
                    ArrayBindingElement::Hole(_) => "_".to_owned(),
                    ArrayBindingElement::Rest(rest) =>
                        format!("...{}", binding_pattern_to_source(&rest.pattern)),
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}
fn type_node_to_source(type_node: &TypeNode) -> String {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => format!(
            "{}{}",
            name.name,
            if arguments.is_empty() {
                String::new()
            } else {
                format!(
                    "<{}>",
                    arguments
                        .iter()
                        .map(type_node_to_source)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        ),
        TypeNodeKind::Qualified { name, arguments } => {
            let mut s = name
                .segments
                .iter()
                .map(|id| id.name.clone())
                .collect::<Vec<_>>()
                .join(".");
            if !arguments.is_empty() {
                s.push_str(&format!(
                    "<{}>",
                    arguments
                        .iter()
                        .map(type_node_to_source)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            s
        }
        TypeNodeKind::Array(element) => format!("{}[]", type_node_to_source(element)),
        TypeNodeKind::Readonly(element) => format!("readonly {}", type_node_to_source(element)),
        TypeNodeKind::Union(types) => types
            .iter()
            .map(type_node_to_source)
            .collect::<Vec<_>>()
            .join(" | "),
        TypeNodeKind::Intersection(types) => types
            .iter()
            .map(type_node_to_source)
            .collect::<Vec<_>>()
            .join(" & "),
        TypeNodeKind::Tuple(elements) => format!(
            "[{}]",
            elements
                .iter()
                .map(type_node_to_source)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TypeNodeKind::Optional(inner) => format!("{}?", type_node_to_source(inner)),
        TypeNodeKind::Parenthesized(inner) => format!("({})", type_node_to_source(inner)),
        TypeNodeKind::Literal(literal) => match literal {
            TypeLiteral::String(s) => format!("{:?}", s.value),
            TypeLiteral::Int(n) => n.clone(),
            TypeLiteral::Float(n) => format!("{n}n"),
            TypeLiteral::Boolean(b) => b.to_string(),
            TypeLiteral::Null => "null".to_owned(),
            TypeLiteral::Undefined => "undefined".to_owned(),
        },
        _ => expression_kind_name(&ExpressionKind::NullLiteral).to_owned(),
    }
}
fn pattern_to_source(pattern: &Pattern) -> String {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Hole => "_".to_owned(),
        PatternKind::Binding(id) => id.name.clone(),
        PatternKind::Literal(PatternLiteral::String(s)) => format!("{:?}", s.value),
        PatternKind::Literal(PatternLiteral::Int(n))
        | PatternKind::Literal(PatternLiteral::Float(n)) => n.clone(),
        PatternKind::Literal(PatternLiteral::Boolean(b)) => b.to_string(),
        PatternKind::Literal(PatternLiteral::Null) => "null".to_owned(),
        PatternKind::Literal(PatternLiteral::Undefined) => "undefined".to_owned(),
        PatternKind::Type { binding, type_node } => {
            binding
                .as_ref()
                .map_or_else(Default::default, |b| format!("{}: ", b.name))
                + &type_node_to_source(type_node)
        }
        PatternKind::Or(patterns) => patterns
            .iter()
            .map(pattern_to_source)
            .collect::<Vec<_>>()
            .join(" | "),
        PatternKind::Array(array) => format!(
            "[{}]",
            array
                .elements
                .iter()
                .map(pattern_to_source)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        PatternKind::Enum { member, .. } => member.name.clone(),
        PatternKind::Rest(inner) => format!("...{}", pattern_to_source(inner)),
        PatternKind::FloatConstant(id) => id.name.clone(),
    }
}
fn expression_to_source(expression: &Expression) -> String {
    if let Some(literal) = literal_to_source(&expression.kind) {
        return literal;
    }
    match &expression.kind {
        ExpressionKind::Identifier(id) => id.name.clone(),
        ExpressionKind::This => "this".to_owned(),
        ExpressionKind::Super => "super".to_owned(),
        ExpressionKind::Member {
            object,
            property,
            optional,
        } => format!(
            "{}{}{}",
            expression_to_source(object),
            if *optional { "?." } else { "." },
            property.name
        ),
        ExpressionKind::Index {
            object,
            index,
            optional,
        } => format!(
            "{}{}[{}]",
            expression_to_source(object),
            if *optional { "?." } else { "" },
            expression_to_source(index)
        ),
        ExpressionKind::Call {
            callee, arguments, ..
        } => format!(
            "{}({})",
            expression_to_source(callee),
            arguments
                .iter()
                .map(|argument| match argument {
                    CallArgument::Expression(e) => expression_to_source(e),
                    CallArgument::Spread(s) => format!("...{}", expression_to_source(&s.argument)),
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => format!(
            "{} {:?} {}",
            expression_to_source(left),
            operator,
            expression_to_source(right)
        ),
        ExpressionKind::Unary { operator, operand } => {
            format!("{:?} {}", operator, expression_to_source(operand))
        }
        ExpressionKind::Parenthesized(inner) => format!("({})", expression_to_source(inner)),
        ExpressionKind::ArrayLiteral(elements) => format!(
            "[{}]",
            elements
                .iter()
                .filter_map(|e| match e {
                    ArrayElement::Expression(e) => Some(expression_to_source(e)),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        ExpressionKind::Arrow(arrow) => format!(
            "({}) => {}",
            arrow
                .parameters
                .iter()
                .map(parameter_to_source)
                .collect::<Vec<_>>()
                .join(", "),
            match &arrow.body {
                ArrowFunctionBody::Expression(e) => expression_to_source(e),
                ArrowFunctionBody::Block(b) => format!(
                    "{{ {} }}",
                    b.statements
                        .iter()
                        .map(statement_to_source)
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
            }
        ),
        ExpressionKind::As {
            expression,
            type_node,
        } => format!(
            "{} as {}",
            expression_to_source(expression),
            type_node_to_source(type_node)
        ),
        ExpressionKind::Template(template) => {
            let mut s = String::from("`");
            for (i, quasi) in template.quasis.iter().enumerate() {
                s.push_str(&quasi.raw);
                if let Some(e) = template.expressions.get(i) {
                    s.push_str("${");
                    s.push_str(&expression_to_source(e));
                    s.push('}');
                }
            }
            s.push('`');
            s
        }
        _ => String::new(),
    }
}
fn class_member_to_source(member: &ClassMember) -> String {
    match &member.kind {
        ClassMemberKind::Field(field) => format!(
            "{};",
            field
                .name
                .as_identifier()
                .map_or_else(Default::default, |id| id.name.clone())
        ),
        ClassMemberKind::Method(method) => format!(
            "{}({}) {{ }}",
            method
                .name
                .as_identifier()
                .map_or_else(Default::default, |id| id.name.clone()),
            method
                .parameters
                .iter()
                .map(parameter_to_source)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => String::new(),
    }
}
fn interface_member_to_source(member: &InterfaceMember) -> String {
    match &member.kind {
        InterfaceMemberKind::Field(field) => format!(
            "{}: {};",
            field
                .name
                .as_identifier()
                .map_or_else(Default::default, |id| id.name.clone()),
            type_node_to_source(&field.type_node)
        ),
        InterfaceMemberKind::Method(method) => format!(
            "{}({}): {};",
            method
                .name
                .as_identifier()
                .map_or_else(Default::default, |id| id.name.clone()),
            method
                .parameters
                .iter()
                .map(parameter_to_source)
                .collect::<Vec<_>>()
                .join(", "),
            method
                .return_type
                .as_ref()
                .map_or_else(|| "void".to_owned(), type_node_to_source)
        ),
        _ => String::new(),
    }
}
fn semantic_matches_type_name(value: &SemanticTypeValue, name: &str) -> bool {
    match value.kind {
        "Keyword" => name == "Type" || (name == "Type.Keyword"),
        "Literal" => name == "Type" || name == "Type.Literal",
        "Class" => name == "Type" || name == "Type.Class",
        "Interface" => name == "Type" || name == "Type.Interface",
        "Enum" => name == "Type" || name == "Type.Enum",
        "Function" => name == "Type" || name == "Type.Function",
        "Union" => name == "Type" || name == "Type.Union",
        "Intersection" => name == "Type" || name == "Type.Intersection",
        "Tuple" => name == "Type" || name == "Type.Tuple",
        "TypeParameter" => name == "Type" || name == "Type.TypeParameter",
        "Member" => name == "Type.Member",
        _ => false,
    }
}

fn write_member_property(
    span: Span,
    object: MacroValue,
    property: &str,
    value: MacroValue,
) -> MacroResult<MacroValue> {
    match object {
        MacroValue::Node(MacroNode::Statement(mut statement)) => {
            match &mut statement.kind {
                StatementKind::Macro(declaration) if property == "isAsync" => {
                    declaration.is_async = truthy(&value);
                    return Ok(MacroValue::Node(MacroNode::Statement(statement)));
                }
                StatementKind::Function(function) if property == "isAsync" => {
                    function.is_async = truthy(&value);
                    return Ok(MacroValue::Node(MacroNode::Statement(statement)));
                }
                _ => {}
            }
            Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "{} does not allow assigning macro field `{property}`",
                    statement_kind_name(&statement.kind)
                ),
            ))
        }
        other => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} does not allow assigning macro field `{property}`",
                other.type_description()
            ),
        )),
    }
}

fn read_statement_member(span: Span, statement: &Statement, name: &str) -> MacroResult<MacroValue> {
    match (&statement.kind, name) {
        (StatementKind::Class(class), "name") => {
            Ok(MacroValue::Node(MacroNode::Identifier(class.name.clone())))
        }
        (StatementKind::Class(class), "members") => Ok(MacroValue::Array(
            class
                .members
                .iter()
                .cloned()
                .map(|member| MacroValue::Node(MacroNode::ClassMember(member)))
                .collect(),
        )),
        (StatementKind::Class(class), "typeParameters") => {
            Ok(type_parameters_value(&class.type_parameters))
        }
        (StatementKind::Function(function), "name") => Ok(MacroValue::Node(MacroNode::Identifier(
            function.name.clone(),
        ))),
        (StatementKind::Function(function), "parameters") => Ok(MacroValue::Array(
            function
                .parameters
                .iter()
                .cloned()
                .map(|parameter| MacroValue::Node(MacroNode::Parameter(parameter)))
                .collect(),
        )),
        (StatementKind::Function(function), "returnType") => Ok(function
            .return_type
            .clone()
            .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
            .unwrap_or(MacroValue::Undefined)),
        (StatementKind::Function(function), "body") => Ok(block_as_statement(&function.body)),
        (StatementKind::Interface(interface), "name") => Ok(MacroValue::Node(
            MacroNode::Identifier(interface.name.clone()),
        )),
        (StatementKind::Interface(interface), "extends") => Ok(MacroValue::Array(
            interface
                .extends
                .iter()
                .cloned()
                .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
                .collect(),
        )),
        (StatementKind::Macro(macro_declaration), "name") => Ok(MacroValue::Node(
            MacroNode::Identifier(macro_declaration.name.clone()),
        )),
        (StatementKind::Macro(macro_declaration), "isAsync") => {
            Ok(MacroValue::Boolean(macro_declaration.is_async))
        }
        (StatementKind::Macro(macro_declaration), "parameters") => Ok(MacroValue::Array(
            macro_declaration
                .parameters
                .iter()
                .cloned()
                .map(|parameter| MacroValue::Node(MacroNode::Parameter(parameter)))
                .collect(),
        )),
        (StatementKind::Macro(macro_declaration), "typeParameters") => {
            Ok(type_parameters_value(&macro_declaration.type_parameters))
        }
        (StatementKind::Macro(macro_declaration), "returnType") => Ok(macro_declaration
            .return_type
            .clone()
            .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
            .unwrap_or(MacroValue::Undefined)),
        (StatementKind::Macro(macro_declaration), "body") => {
            Ok(block_as_statement(&macro_declaration.body))
        }
        (StatementKind::Import(import), "source") => {
            Ok(MacroValue::String(import.source.value.clone()))
        }
        (StatementKind::Block(block), "statements") => Ok(MacroValue::Array(
            block
                .statements
                .iter()
                .cloned()
                .map(|statement| MacroValue::Node(MacroNode::Statement(Box::new(statement))))
                .collect(),
        )),
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} does not expose macro field `{name}`",
                statement_kind_name(&statement.kind)
            ),
        )),
    }
}

fn read_class_member(span: Span, member: &ClassMember, name: &str) -> MacroResult<MacroValue> {
    match &member.kind {
        ClassMemberKind::Field(field) if name == "name" => Ok(member_name_value(&field.name)),
        ClassMemberKind::Field(field) if name == "type" => Ok(field
            .type_node
            .clone()
            .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
            .unwrap_or(MacroValue::Undefined)),
        ClassMemberKind::Method(method) if name == "name" => Ok(member_name_value(&method.name)),
        ClassMemberKind::Method(method) if name == "parameters" => Ok(MacroValue::Array(
            method
                .parameters
                .iter()
                .cloned()
                .map(|parameter| MacroValue::Node(MacroNode::Parameter(parameter)))
                .collect(),
        )),
        ClassMemberKind::Method(method) if name == "returnType" => Ok(method
            .return_type
            .clone()
            .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
            .unwrap_or(MacroValue::Undefined)),
        ClassMemberKind::Method(method) if name == "body" => Ok(block_as_statement(&method.body)),
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} does not expose macro field `{name}`",
                class_member_kind_name(&member.kind)
            ),
        )),
    }
}

fn read_type_member(span: Span, type_node: &TypeNode, name: &str) -> MacroResult<MacroValue> {
    match (&type_node.kind, name) {
        (TypeNodeKind::Named { name, .. }, "name") => {
            Ok(MacroValue::Node(MacroNode::Identifier(name.clone())))
        }
        (TypeNodeKind::Named { arguments, .. }, "arguments") => Ok(MacroValue::Array(
            arguments
                .iter()
                .cloned()
                .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
                .collect(),
        )),
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} does not expose macro field `{name}`",
                type_kind_name(&type_node.kind)
            ),
        )),
    }
}

fn member_name_value(name: &MemberName) -> MacroValue {
    match name {
        MemberName::Identifier(identifier) => {
            MacroValue::Node(MacroNode::Identifier(identifier.clone()))
        }
        MemberName::String(string) => {
            MacroValue::Node(MacroNode::Expression(Box::new(Expression {
                span: string.span,
                kind: ExpressionKind::StringLiteral(string.clone()),
            })))
        }
        MemberName::Number { span, text } => {
            MacroValue::Node(MacroNode::Expression(Box::new(Expression {
                span: *span,
                kind: ExpressionKind::IntLiteral(text.clone()),
            })))
        }
        MemberName::Computed(expression) => {
            MacroValue::Node(MacroNode::Expression(expression.clone()))
        }
    }
}

fn type_parameters_value(parameters: &[TypeParameter]) -> MacroValue {
    MacroValue::Array(
        parameters
            .iter()
            .filter_map(|parameter| {
                parameter
                    .default
                    .as_ref()
                    .map(|default| MacroValue::Node(MacroNode::Type(Box::new(default.clone()))))
            })
            .collect(),
    )
}

fn block_as_statement(block: &BlockStatement) -> MacroValue {
    MacroValue::Node(MacroNode::Statement(Box::new(Statement {
        span: block.span,
        kind: StatementKind::Block(block.clone()),
    })))
}

fn pattern_literal_matches(literal: &PatternLiteral, value: &MacroValue) -> bool {
    match (literal, value) {
        (PatternLiteral::Int(left), MacroValue::Int(right)) => {
            crate::annotations::parse_int_literal(left).is_some_and(|left| left == *right)
        }
        (PatternLiteral::Float(left), MacroValue::Float(right)) => {
            crate::annotations::parse_float_literal(left).is_some_and(|left| left == *right)
        }
        (PatternLiteral::String(left), MacroValue::String(right)) => left.value == *right,
        (PatternLiteral::Boolean(left), MacroValue::Boolean(right)) => left == right,
        (PatternLiteral::Null, MacroValue::Null) => true,
        (PatternLiteral::Undefined, MacroValue::Undefined) => true,
        _ => false,
    }
}

fn special_constant_matches(identifier: &Identifier, value: &MacroValue) -> MacroResult<bool> {
    Ok(match identifier.name.as_str() {
        "NaN" | "Infinity" | "-Infinity" => matches!(value, MacroValue::Float(number)
            if crate::pattern_values::matches_special_number(&identifier.name, *number)),
        "undefined" => matches!(value, MacroValue::Undefined),
        "null" => matches!(value, MacroValue::Null),
        "true" => matches!(value, MacroValue::Boolean(true)),
        "false" => matches!(value, MacroValue::Boolean(false)),
        _ => {
            return Err(MacroError::new(
                identifier.span,
                "macro-unsupported",
                format!(
                    "macro match does not support special constant `{}`",
                    identifier.name
                ),
            ));
        }
    })
}

#[derive(Debug, Clone)]
struct QuoteInterpolation {
    span: Span,
    is_spread: bool,
    value: Option<MacroValue>,
}

fn take_single_interpolation(
    interpolations: &mut [QuoteInterpolation],
    span: Span,
) -> MacroResult<Option<MacroValue>> {
    let Some(interpolation) = interpolations.iter_mut().find(|item| item.span == span) else {
        return Ok(None);
    };
    if interpolation.is_spread {
        return Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            "a spread quote interpolation is only valid in a node list position",
        ));
    }
    interpolation.value.take().map(Some).ok_or_else(|| {
        MacroError::new(
            span,
            "macro-quote-interpolation",
            "a quote interpolation cannot be used more than once",
        )
    })
}

fn take_spread_interpolation(
    interpolations: &mut [QuoteInterpolation],
    span: Span,
) -> MacroResult<Option<MacroValue>> {
    let Some(interpolation) = interpolations.iter_mut().find(|item| item.span == span) else {
        return Ok(None);
    };
    if !interpolation.is_spread {
        return Ok(None);
    }
    interpolation.value.take().map(Some).ok_or_else(|| {
        MacroError::new(
            span,
            "macro-quote-interpolation",
            "a quote interpolation cannot be used more than once",
        )
    })
}

fn ensure_interpolations_consumed(interpolations: &[QuoteInterpolation]) -> MacroResult<()> {
    if let Some(interpolation) = interpolations
        .iter()
        .find(|interpolation| interpolation.value.is_some())
    {
        return Err(MacroError::new(
            interpolation.span,
            "macro-quote-interpolation",
            "a quote interpolation was not inserted in a valid AST position",
        ));
    }
    Ok(())
}

fn substitute_quote_node(
    node: QuoteNode,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<MacroNode> {
    let result = match node {
        QuoteNode::SourceFile(source_file) => {
            let source_file = *source_file;
            MacroNode::SourceFile(Box::new(SourceFile {
                span: source_file.span,
                statements: substitute_statement_list(source_file.statements, interpolations)?,
                kind: source_file.kind,
                ambient_spans: source_file.ambient_spans,
                quote_modules: source_file.quote_modules,
            }))
        }
        QuoteNode::Type(type_node) => {
            MacroNode::Type(Box::new(substitute_type_node(type_node, interpolations)?))
        }
        QuoteNode::Statement(statement) => {
            MacroNode::Statement(Box::new(substitute_statement(*statement, interpolations)?))
        }
        QuoteNode::Expression(expression) => MacroNode::Expression(Box::new(
            substitute_expression(*expression, interpolations)?,
        )),
        QuoteNode::Pattern(pattern) => {
            MacroNode::Pattern(substitute_pattern(pattern, interpolations)?)
        }
        QuoteNode::Identifier(identifier) => {
            MacroNode::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        QuoteNode::Annotation(annotation) => {
            MacroNode::Annotation(substitute_annotation(annotation, interpolations)?)
        }
    };
    ensure_interpolations_consumed(interpolations)?;
    Ok(result)
}

fn substitute_statement_list(
    statements: Vec<Statement>,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Vec<Statement>> {
    let mut result = Vec::with_capacity(statements.len());
    for statement in statements {
        if let Some(value) = take_spread_interpolation(interpolations, statement.span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    statement.span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of AST nodes",
                ));
            };
            for value in values {
                result.push(value_to_statement(value, statement.span)?);
            }
        } else {
            result.push(substitute_statement(statement, interpolations)?);
        }
    }
    Ok(result)
}

fn substitute_class_member_list(
    members: Vec<ClassMember>,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Vec<ClassMember>> {
    let mut result = Vec::with_capacity(members.len());
    for member in members {
        if let Some(value) = take_spread_interpolation(interpolations, member.span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    member.span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of class members",
                ));
            };
            for value in values {
                result.push(value_to_class_member(value, member.span)?);
            }
        } else {
            result.push(substitute_class_member(member, interpolations)?);
        }
    }
    Ok(result)
}

fn substitute_interface_body(
    interface: &mut InterfaceDeclaration,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<()> {
    let members = std::mem::take(&mut interface.members);
    let mut result = Vec::with_capacity(members.len());
    for member in members {
        let span = member.span;
        if let Some(value) = take_spread_interpolation(interpolations, span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of interface members",
                ));
            };
            let annotations = substitute_annotations(member.annotations, interpolations)?;
            for value in values {
                let mut member = value_to_interface_member(value, span)?;
                if !annotations.is_empty() {
                    let mut annotations = annotations.clone();
                    annotations.append(&mut member.annotations);
                    member.annotations = annotations;
                }
                result.push(member);
            }
        } else {
            result.push(substitute_interface_member(member, interpolations)?);
        }
    }
    interface.members = result;
    Ok(())
}

fn substitute_parameter_list(
    parameters: Vec<Parameter>,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Vec<Parameter>> {
    let mut result = Vec::with_capacity(parameters.len());
    for parameter in parameters {
        if let Some(value) = take_spread_interpolation(interpolations, parameter.span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    parameter.span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of parameters",
                ));
            };
            for value in values {
                result.push(value_to_parameter(value, parameter.span)?);
            }
        } else {
            result.push(substitute_parameter(parameter, interpolations)?);
        }
    }
    Ok(result)
}

fn substitute_type_list(
    types: Vec<TypeNode>,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Vec<TypeNode>> {
    let mut result = Vec::with_capacity(types.len());
    for type_node in types {
        if let Some(value) = take_spread_interpolation(interpolations, type_node.span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    type_node.span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of type nodes",
                ));
            };
            for value in values {
                result.push(value_to_type_node(value, type_node.span)?);
            }
        } else {
            result.push(substitute_type_node(type_node, interpolations)?);
        }
    }
    Ok(result)
}

fn value_to_statement(value: MacroValue, span: Span) -> MacroResult<Statement> {
    match value {
        MacroValue::Node(MacroNode::Statement(statement)) => Ok(*statement),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a statement list interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_class_member(value: MacroValue, span: Span) -> MacroResult<ClassMember> {
    match value {
        MacroValue::Node(MacroNode::ClassMember(member)) => Ok(member),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a class-member list interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_interface_member(value: MacroValue, span: Span) -> MacroResult<InterfaceMember> {
    match value {
        MacroValue::Node(MacroNode::InterfaceMember(member)) => Ok(member),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "an interface-member list interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_parameter(value: MacroValue, span: Span) -> MacroResult<Parameter> {
    match value {
        MacroValue::Node(MacroNode::Parameter(parameter)) => Ok(parameter),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a parameter list interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_expression(value: MacroValue, span: Span) -> MacroResult<Expression> {
    match value {
        MacroValue::Node(MacroNode::Expression(expression)) => Ok(*expression),
        MacroValue::Node(MacroNode::Identifier(identifier)) => Ok(Expression {
            span: identifier.span,
            kind: ExpressionKind::Identifier(identifier),
        }),
        MacroValue::Node(MacroNode::Type(type_node)) => {
            let TypeNodeKind::Literal(literal) = type_node.kind else {
                return Err(MacroError::new(
                    span,
                    "macro-quote-interpolation",
                    "an expression interpolation cannot contain a non-literal type node",
                ));
            };
            let kind = match literal {
                TypeLiteral::String(string) => ExpressionKind::StringLiteral(string),
                TypeLiteral::Int(number) => ExpressionKind::IntLiteral(number),
                TypeLiteral::Float(bigint) => ExpressionKind::FloatLiteral(bigint),
                TypeLiteral::Boolean(boolean) => ExpressionKind::BooleanLiteral(boolean),
                TypeLiteral::Null => ExpressionKind::NullLiteral,
                TypeLiteral::Undefined => ExpressionKind::UndefinedLiteral,
            };
            Ok(Expression {
                span: type_node.span,
                kind,
            })
        }
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "an expression interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_identifier(value: MacroValue, span: Span) -> MacroResult<Identifier> {
    match value {
        MacroValue::Node(MacroNode::Identifier(identifier)) => Ok(identifier),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "an identifier interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_type_node(value: MacroValue, span: Span) -> MacroResult<TypeNode> {
    match value {
        MacroValue::Node(MacroNode::Type(type_node)) => Ok(*type_node),
        MacroValue::Node(MacroNode::Expression(expression)) => {
            let literal = match expression.kind {
                ExpressionKind::StringLiteral(string) => TypeLiteral::String(string),
                ExpressionKind::IntLiteral(number) => TypeLiteral::Int(number),
                ExpressionKind::FloatLiteral(bigint) => TypeLiteral::Float(bigint),
                ExpressionKind::BooleanLiteral(boolean) => TypeLiteral::Boolean(boolean),
                ExpressionKind::NullLiteral => TypeLiteral::Null,
                ExpressionKind::UndefinedLiteral => TypeLiteral::Undefined,
                _ => {
                    return Err(MacroError::new(
                        span,
                        "macro-quote-interpolation",
                        "a type interpolation cannot contain a non-literal expression",
                    ));
                }
            };
            Ok(TypeNode {
                span: expression.span,
                kind: TypeNodeKind::Literal(literal),
            })
        }
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a type interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_pattern(value: MacroValue, span: Span) -> MacroResult<Pattern> {
    match value {
        MacroValue::Node(MacroNode::Pattern(pattern)) => Ok(pattern),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a pattern interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_annotation(value: MacroValue, span: Span) -> MacroResult<Annotation> {
    match value {
        MacroValue::Node(MacroNode::Annotation(annotation)) => Ok(annotation),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "an annotation interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn substitute_statement(
    statement: Statement,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Statement> {
    if let Some(value) = take_single_interpolation(interpolations, statement.span)? {
        return value_to_statement(value, statement.span);
    }
    let span = statement.span;
    let kind = match statement.kind {
        StatementKind::Import(mut import) => {
            import.annotations = substitute_annotations(import.annotations, interpolations)?;
            if let Some(identifier) = import.default_import.take() {
                import.default_import = Some(substitute_identifier(identifier, interpolations)?);
            }
            if let Some(identifier) = import.namespace_import.take() {
                import.namespace_import = Some(substitute_identifier(identifier, interpolations)?);
            }
            for specifier in &mut import.named_imports {
                specifier.imported =
                    substitute_module_export_name(specifier.imported.clone(), interpolations)?;
                if let Some(local) = specifier.local.take() {
                    specifier.local = Some(substitute_identifier(local, interpolations)?);
                }
            }
            StatementKind::Import(import)
        }
        StatementKind::Export(export) => StatementKind::Export(ExportDeclaration {
            span: export.span,
            kind: match export.kind {
                ExportKind::Declaration(declaration) => ExportKind::Declaration(Box::new(
                    substitute_statement(*declaration, interpolations)?,
                )),
                ExportKind::DefaultDeclaration(declaration) => ExportKind::DefaultDeclaration(
                    Box::new(substitute_statement(*declaration, interpolations)?),
                ),
                ExportKind::DefaultExpression(expression) => ExportKind::DefaultExpression(
                    substitute_expression(expression, interpolations)?,
                ),
                ExportKind::Named {
                    is_type_only,
                    mut specifiers,
                    source,
                } => {
                    for specifier in &mut specifiers {
                        specifier.local =
                            substitute_module_export_name(specifier.local.clone(), interpolations)?;
                        if let Some(exported) = specifier.exported.take() {
                            specifier.exported =
                                Some(substitute_module_export_name(exported, interpolations)?);
                        }
                    }
                    ExportKind::Named {
                        is_type_only,
                        specifiers,
                        source,
                    }
                }
                ExportKind::All {
                    is_type_only,
                    namespace,
                    source,
                } => ExportKind::All {
                    is_type_only,
                    namespace: namespace
                        .map(|namespace| substitute_module_export_name(namespace, interpolations))
                        .transpose()?,
                    source,
                },
            },
        }),
        StatementKind::Function(mut function) => {
            function.annotations = substitute_annotations(function.annotations, interpolations)?;
            function.name = substitute_identifier(function.name, interpolations)?;
            function.type_parameters = function
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            function.parameters = substitute_parameter_list(function.parameters, interpolations)?;
            if let Some(return_type) = function.return_type.take() {
                function.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            function.body = substitute_block(function.body, interpolations)?;
            StatementKind::Function(function)
        }
        StatementKind::Class(mut class) => {
            class.annotations = substitute_annotations(class.annotations, interpolations)?;
            class.name = substitute_identifier(class.name, interpolations)?;
            class.type_parameters = class
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            class.extends = match class.extends {
                Some(ClassHeritage::Type(type_node)) => Some(ClassHeritage::Type(
                    substitute_type_node(type_node, interpolations)?,
                )),
                Some(ClassHeritage::Expression(expression)) => Some(ClassHeritage::Expression(
                    substitute_expression(expression, interpolations)?,
                )),
                None => None,
            };
            class.implements = substitute_type_list(class.implements, interpolations)?;
            class.members = substitute_class_member_list(class.members, interpolations)?;
            StatementKind::Class(class)
        }
        StatementKind::Enum(mut enum_declaration) => {
            enum_declaration.annotations =
                substitute_annotations(enum_declaration.annotations, interpolations)?;
            enum_declaration.name = substitute_identifier(enum_declaration.name, interpolations)?;
            enum_declaration.type_parameters = enum_declaration
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            for member in &mut enum_declaration.members {
                member.name = substitute_identifier(member.name.clone(), interpolations)?;
                if let Some(fields) = &mut member.fields {
                    for field in fields {
                        field.name = substitute_identifier(field.name.clone(), interpolations)?;
                        field.type_node =
                            substitute_type_node(field.type_node.clone(), interpolations)?;
                    }
                }
                if let Some(initializer) = member.initializer.take() {
                    member.initializer = Some(substitute_expression(initializer, interpolations)?);
                }
            }
            StatementKind::Enum(enum_declaration)
        }
        StatementKind::Interface(mut interface) => {
            interface.annotations = substitute_annotations(interface.annotations, interpolations)?;
            interface.name = substitute_identifier(interface.name, interpolations)?;
            interface.type_parameters = interface
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            interface.extends = substitute_type_list(interface.extends, interpolations)?;
            substitute_interface_body(&mut interface, interpolations)?;
            StatementKind::Interface(interface)
        }
        StatementKind::TypeAlias(alias) => {
            StatementKind::TypeAlias(substitute_type_alias_declaration(alias, interpolations)?)
        }
        StatementKind::Namespace(mut namespace) => {
            namespace.annotations = substitute_annotations(namespace.annotations, interpolations)?;
            namespace.name = substitute_entity_name(namespace.name, interpolations)?;
            namespace.body = substitute_statement_list(namespace.body, interpolations)?;
            StatementKind::Namespace(namespace)
        }
        StatementKind::Annotation(mut annotation) => {
            annotation.annotations =
                substitute_annotations(annotation.annotations, interpolations)?;
            annotation.name = substitute_identifier(annotation.name, interpolations)?;
            if let Some(constructor) = &mut annotation.constructor {
                constructor.parameters =
                    substitute_parameter_list(constructor.parameters.clone(), interpolations)?;
                constructor.body = substitute_block(constructor.body.clone(), interpolations)?;
            }
            StatementKind::Annotation(annotation)
        }
        StatementKind::Macro(mut declaration) => {
            declaration.annotations =
                substitute_annotations(declaration.annotations, interpolations)?;
            declaration.name = substitute_identifier(declaration.name, interpolations)?;
            declaration.type_parameters = declaration
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            declaration.parameters =
                substitute_parameter_list(declaration.parameters, interpolations)?;
            if let Some(return_type) = declaration.return_type.take() {
                declaration.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            declaration.body = substitute_block(declaration.body, interpolations)?;
            StatementKind::Macro(declaration)
        }
        StatementKind::DeclareGlobal(mut global) => {
            global.body = substitute_statement_list(global.body, interpolations)?;
            StatementKind::DeclareGlobal(global)
        }
        StatementKind::Variable(mut variable) => {
            for declaration in &mut variable.declarations {
                declaration.pattern =
                    substitute_binding_pattern(declaration.pattern.clone(), interpolations)?;
                if let Some(type_node) = declaration.type_node.take() {
                    declaration.type_node = Some(substitute_type_node(type_node, interpolations)?);
                }
                if let Some(initializer) = declaration.initializer.take() {
                    declaration.initializer =
                        Some(substitute_expression(initializer, interpolations)?);
                }
            }
            StatementKind::Variable(variable)
        }
        StatementKind::Return(mut return_statement) => {
            if let Some(argument) = return_statement.argument.take() {
                return_statement.argument = Some(substitute_expression(argument, interpolations)?);
            }
            StatementKind::Return(return_statement)
        }
        StatementKind::If(mut if_statement) => {
            if_statement.condition = substitute_expression(if_statement.condition, interpolations)?;
            if_statement.then_branch = Box::new(substitute_statement(
                *if_statement.then_branch,
                interpolations,
            )?);
            if let Some(else_branch) = if_statement.else_branch.take() {
                if_statement.else_branch = Some(Box::new(substitute_statement(
                    *else_branch,
                    interpolations,
                )?));
            }
            StatementKind::If(if_statement)
        }
        StatementKind::While(mut while_statement) => {
            while_statement.condition =
                substitute_expression(while_statement.condition, interpolations)?;
            while_statement.body =
                Box::new(substitute_statement(*while_statement.body, interpolations)?);
            StatementKind::While(while_statement)
        }
        StatementKind::DoWhile(mut do_while) => {
            do_while.body = Box::new(substitute_statement(*do_while.body, interpolations)?);
            do_while.condition = substitute_expression(do_while.condition, interpolations)?;
            StatementKind::DoWhile(do_while)
        }
        StatementKind::For(mut for_statement) => {
            for_statement.initializer = match for_statement.initializer {
                Some(ForInitializer::Variable(mut variable)) => {
                    variable = substitute_variable_statement(variable, interpolations)?;
                    Some(ForInitializer::Variable(variable))
                }
                Some(ForInitializer::Expression(expression)) => Some(ForInitializer::Expression(
                    substitute_expression(expression, interpolations)?,
                )),
                None => None,
            };
            for_statement.condition = for_statement
                .condition
                .map(|condition| substitute_expression(condition, interpolations))
                .transpose()?;
            for_statement.update = for_statement
                .update
                .map(|update| substitute_expression(update, interpolations))
                .transpose()?;
            for_statement.body =
                Box::new(substitute_statement(*for_statement.body, interpolations)?);
            StatementKind::For(for_statement)
        }
        StatementKind::ForIn(mut for_in) => {
            for_in.binding = substitute_for_each_binding(for_in.binding, interpolations)?;
            for_in.expression = substitute_expression(for_in.expression, interpolations)?;
            for_in.body = Box::new(substitute_statement(*for_in.body, interpolations)?);
            StatementKind::ForIn(for_in)
        }
        StatementKind::ForOf(mut for_of) => {
            for_of.binding = substitute_for_each_binding(for_of.binding, interpolations)?;
            for_of.expression = substitute_expression(for_of.expression, interpolations)?;
            for_of.body = Box::new(substitute_statement(*for_of.body, interpolations)?);
            StatementKind::ForOf(for_of)
        }
        StatementKind::Break(branch) => StatementKind::Break(branch),
        StatementKind::Continue(continue_statement) => StatementKind::Continue(continue_statement),
        StatementKind::Try(mut try_statement) => {
            try_statement.body = substitute_block(try_statement.body, interpolations)?;
            for clause in &mut try_statement.catch_clauses {
                if let Some(parameter) = &mut clause.parameter {
                    parameter.name = substitute_identifier(parameter.name.clone(), interpolations)?;
                    if let Some(type_node) = parameter.type_node.take() {
                        parameter.type_node =
                            Some(substitute_type_node(type_node, interpolations)?);
                    }
                    if let Some(pattern) = parameter.pattern.take() {
                        parameter.pattern = Some(substitute_pattern(pattern, interpolations)?);
                    }
                    if let Some(guard) = parameter.guard.take() {
                        parameter.guard = Some(substitute_expression(guard, interpolations)?);
                    }
                }
                clause.body = substitute_block(clause.body.clone(), interpolations)?;
            }
            if let Some(finally_body) = try_statement.finally_body.take() {
                try_statement.finally_body = Some(substitute_block(finally_body, interpolations)?);
            }
            StatementKind::Try(try_statement)
        }
        StatementKind::Using(mut using_statement) => {
            for declaration in &mut using_statement.declarations {
                declaration.name = substitute_identifier(declaration.name.clone(), interpolations)?;
                if let Some(type_node) = declaration.type_node.take() {
                    declaration.type_node = Some(substitute_type_node(type_node, interpolations)?);
                }
                declaration.initializer =
                    substitute_expression(declaration.initializer.clone(), interpolations)?;
            }
            StatementKind::Using(using_statement)
        }
        StatementKind::Block(block) => {
            StatementKind::Block(substitute_block(block, interpolations)?)
        }
        StatementKind::Expression(mut expression) => {
            expression.expression = substitute_expression(expression.expression, interpolations)?;
            StatementKind::Expression(expression)
        }
        StatementKind::Empty => StatementKind::Empty,
    };
    Ok(Statement { span, kind })
}

fn substitute_variable_statement(
    mut variable: VariableStatement,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<VariableStatement> {
    for declaration in &mut variable.declarations {
        declaration.pattern =
            substitute_binding_pattern(declaration.pattern.clone(), interpolations)?;
        if let Some(type_node) = declaration.type_node.take() {
            declaration.type_node = Some(substitute_type_node(type_node, interpolations)?);
        }
        if let Some(initializer) = declaration.initializer.take() {
            declaration.initializer = Some(substitute_expression(initializer, interpolations)?);
        }
    }
    Ok(variable)
}

fn substitute_for_each_binding(
    binding: ForEachBinding,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<ForEachBinding> {
    Ok(match binding {
        ForEachBinding::Variable(variable) => {
            ForEachBinding::Variable(substitute_variable_statement(variable, interpolations)?)
        }
        ForEachBinding::Expression(expression) => {
            ForEachBinding::Expression(substitute_expression(expression, interpolations)?)
        }
    })
}

fn substitute_binding_pattern(
    pattern: BindingPattern,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<BindingPattern> {
    Ok(match pattern {
        BindingPattern::Identifier(identifier) => {
            BindingPattern::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        BindingPattern::Array(array) => BindingPattern::Array(ArrayBindingPattern {
            span: array.span,
            elements: array
                .elements
                .into_iter()
                .map(|element| match element {
                    ArrayBindingElement::Binding {
                        span,
                        pattern,
                        default_value,
                    } => Ok(ArrayBindingElement::Binding {
                        span,
                        pattern: substitute_binding_pattern(pattern, interpolations)?,
                        default_value: default_value
                            .map(|value| substitute_expression(value, interpolations))
                            .transpose()?,
                    }),
                    ArrayBindingElement::Hole(span) => Ok(ArrayBindingElement::Hole(span)),
                    ArrayBindingElement::Rest(rest) => {
                        Ok(ArrayBindingElement::Rest(BindingRestElement {
                            span: rest.span,
                            pattern: Box::new(substitute_binding_pattern(
                                *rest.pattern,
                                interpolations,
                            )?),
                        }))
                    }
                })
                .collect::<MacroResult<Vec<_>>>()?,
        }),
    })
}

fn substitute_class_member(
    member: ClassMember,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<ClassMember> {
    let span = member.span;
    if let Some(value) = take_single_interpolation(interpolations, span)? {
        let mut annotations = substitute_annotations(member.annotations, interpolations)?;
        let mut member = value_to_class_member(value, span)?;
        annotations.append(&mut member.annotations);
        member.annotations = annotations;
        return Ok(member);
    }
    let annotations = substitute_annotations(member.annotations, interpolations)?;
    let kind = match member.kind {
        ClassMemberKind::Field(mut field) => {
            field.name = substitute_member_name(field.name, interpolations)?;
            if let Some(type_node) = field.type_node.take() {
                field.type_node = Some(substitute_type_node(type_node, interpolations)?);
            }
            if let Some(initializer) = field.initializer.take() {
                field.initializer = Some(substitute_expression(initializer, interpolations)?);
            }
            ClassMemberKind::Field(field)
        }
        ClassMemberKind::Method(mut method) => {
            method.name = substitute_member_name(method.name, interpolations)?;
            method.type_parameters = method
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            method.parameters = substitute_parameter_list(method.parameters, interpolations)?;
            if let Some(return_type) = method.return_type.take() {
                method.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            method.body = substitute_block(method.body, interpolations)?;
            ClassMemberKind::Method(method)
        }
        ClassMemberKind::Getter(mut accessor) => {
            accessor.name = substitute_member_name(accessor.name, interpolations)?;
            accessor.parameters = substitute_parameter_list(accessor.parameters, interpolations)?;
            if let Some(return_type) = accessor.return_type.take() {
                accessor.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            if let Some(body) = accessor.body.take() {
                accessor.body = Some(substitute_block(body, interpolations)?);
            }
            ClassMemberKind::Getter(accessor)
        }
        ClassMemberKind::Setter(mut accessor) => {
            accessor.name = substitute_member_name(accessor.name, interpolations)?;
            accessor.parameters = substitute_parameter_list(accessor.parameters, interpolations)?;
            if let Some(return_type) = accessor.return_type.take() {
                accessor.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            if let Some(body) = accessor.body.take() {
                accessor.body = Some(substitute_block(body, interpolations)?);
            }
            ClassMemberKind::Setter(accessor)
        }
        ClassMemberKind::Constructor(mut constructor) => {
            constructor.type_parameters = constructor
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            constructor.parameters =
                substitute_parameter_list(constructor.parameters, interpolations)?;
            constructor.body = substitute_block(constructor.body, interpolations)?;
            ClassMemberKind::Constructor(constructor)
        }
        ClassMemberKind::IndexSignature(mut signature) => {
            signature.parameter_name =
                substitute_identifier(signature.parameter_name, interpolations)?;
            signature.parameter_type =
                substitute_type_node(signature.parameter_type, interpolations)?;
            signature.type_node = substitute_type_node(signature.type_node, interpolations)?;
            ClassMemberKind::IndexSignature(signature)
        }
        ClassMemberKind::StaticBlock(mut block) => {
            block.body = substitute_block(block.body, interpolations)?;
            ClassMemberKind::StaticBlock(block)
        }
    };
    Ok(ClassMember {
        span,
        annotations,
        kind,
    })
}

fn substitute_interface_member_kind(
    kind: &mut InterfaceMemberKind,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<()> {
    match kind {
        InterfaceMemberKind::Field(field) => {
            field.name = substitute_member_name(field.name.clone(), interpolations)?;
            field.type_node = substitute_type_node(field.type_node.clone(), interpolations)?;
        }
        InterfaceMemberKind::Method(method)
        | InterfaceMemberKind::Getter(method)
        | InterfaceMemberKind::Setter(method) => {
            method.name = substitute_member_name(method.name.clone(), interpolations)?;
            method.type_parameters = method
                .type_parameters
                .clone()
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            method.parameters =
                substitute_parameter_list(method.parameters.clone(), interpolations)?;
            if let Some(return_type) = method.return_type.take() {
                method.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            if let Some(body) = method.body.take() {
                method.body = Some(substitute_block(body, interpolations)?);
            }
        }
        InterfaceMemberKind::IndexSignature(signature) => {
            signature.parameter_name =
                substitute_identifier(signature.parameter_name.clone(), interpolations)?;
            signature.parameter_type =
                substitute_type_node(signature.parameter_type.clone(), interpolations)?;
            signature.type_node =
                substitute_type_node(signature.type_node.clone(), interpolations)?;
        }
        InterfaceMemberKind::CallSignature(signature)
        | InterfaceMemberKind::ConstructSignature(signature) => {
            signature.type_parameters = signature
                .type_parameters
                .clone()
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            signature.parameters =
                substitute_parameter_list(signature.parameters.clone(), interpolations)?;
            signature.return_type =
                substitute_type_node(signature.return_type.clone(), interpolations)?;
        }
    }
    Ok(())
}

fn substitute_type_alias_declaration(
    mut alias: TypeAliasDeclaration,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeAliasDeclaration> {
    alias.annotations = substitute_annotations(alias.annotations, interpolations)?;
    alias.name = substitute_identifier(alias.name, interpolations)?;
    alias.type_parameters = alias
        .type_parameters
        .into_iter()
        .map(|parameter| substitute_type_parameter(parameter, interpolations))
        .collect::<MacroResult<Vec<_>>>()?;
    if let Some(return_type) = alias.return_type.take() {
        alias.return_type = Some(substitute_type_node(return_type, interpolations)?);
    }
    alias.body = match alias.body {
        TypeAliasBody::Alias(type_node) => {
            TypeAliasBody::Alias(substitute_type_node(type_node, interpolations)?)
        }
        TypeAliasBody::Computation(block) => {
            TypeAliasBody::Computation(substitute_type_computation_block(block, interpolations)?)
        }
    };
    Ok(alias)
}

fn substitute_type_computation_block(
    block: TypeComputationBlock,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeComputationBlock> {
    let statements = block
        .statements
        .into_iter()
        .map(|statement| substitute_type_computation_statement(statement, interpolations))
        .collect::<MacroResult<Vec<_>>>()?;
    Ok(TypeComputationBlock {
        span: block.span,
        statements,
    })
}

fn substitute_type_computation_statement(
    statement: TypeComputationStatement,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeComputationStatement> {
    match statement {
        TypeComputationStatement::TypeAlias(alias) => Ok(TypeComputationStatement::TypeAlias(
            substitute_type_alias_declaration(alias, interpolations)?,
        )),
        TypeComputationStatement::Return(mut return_type) => {
            return_type.type_node = substitute_type_node(return_type.type_node, interpolations)?;
            Ok(TypeComputationStatement::Return(return_type))
        }
        TypeComputationStatement::If(if_statement) => {
            Ok(TypeComputationStatement::If(TypeComputationIfStatement {
                span: if_statement.span,
                condition: substitute_type_node(if_statement.condition, interpolations)?,
                then_branch: substitute_type_computation_block(
                    if_statement.then_branch,
                    interpolations,
                )?,
                else_branch: match if_statement.else_branch {
                    Some(else_branch) => Some(Box::new(substitute_type_computation_statement(
                        *else_branch,
                        interpolations,
                    )?)),
                    None => None,
                },
            }))
        }
        TypeComputationStatement::Block(block) => Ok(TypeComputationStatement::Block(
            substitute_type_computation_block(block, interpolations)?,
        )),
    }
}

fn substitute_interface_member(
    member: InterfaceMember,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<InterfaceMember> {
    let span = member.span;
    if let Some(value) = take_single_interpolation(interpolations, span)? {
        let mut annotations = substitute_annotations(member.annotations, interpolations)?;
        let mut member = value_to_interface_member(value, span)?;
        annotations.append(&mut member.annotations);
        member.annotations = annotations;
        return Ok(member);
    }
    let annotations = substitute_annotations(member.annotations, interpolations)?;
    let mut kind = member.kind;
    substitute_interface_member_kind(&mut kind, interpolations)?;
    Ok(InterfaceMember {
        span,
        annotations,
        kind,
    })
}

fn substitute_identifier(
    identifier: Identifier,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Identifier> {
    if let Some(value) = take_single_interpolation(interpolations, identifier.span)? {
        return value_to_identifier(value, identifier.span);
    }
    Ok(identifier)
}

fn substitute_entity_name(
    entity_name: EntityName,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<EntityName> {
    Ok(EntityName {
        span: entity_name.span,
        segments: entity_name
            .segments
            .into_iter()
            .map(|segment| substitute_identifier(segment, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

fn substitute_annotations(
    annotations: Vec<Annotation>,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Vec<Annotation>> {
    annotations
        .into_iter()
        .map(|annotation| substitute_annotation(annotation, interpolations))
        .collect()
}

fn substitute_annotation(
    annotation: Annotation,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Annotation> {
    if let Some(value) = take_single_interpolation(interpolations, annotation.span)? {
        return value_to_annotation(value, annotation.span);
    }
    Ok(Annotation {
        span: annotation.span,
        name: substitute_entity_name(annotation.name, interpolations)?,
        arguments: annotation
            .arguments
            .into_iter()
            .map(|argument| match argument {
                AnnotationArgument::Expression(expression) => Ok(AnnotationArgument::Expression(
                    substitute_expression(expression, interpolations)?,
                )),
                AnnotationArgument::Type(type_node) => Ok(AnnotationArgument::Type(
                    substitute_type_node(type_node, interpolations)?,
                )),
                AnnotationArgument::Spread(spread) => {
                    Ok(AnnotationArgument::Spread(SpreadElement {
                        span: spread.span,
                        argument: Box::new(substitute_expression(
                            *spread.argument,
                            interpolations,
                        )?),
                    }))
                }
            })
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

fn substitute_module_export_name(
    name: ModuleExportName,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<ModuleExportName> {
    Ok(match name {
        ModuleExportName::Identifier(identifier) => {
            ModuleExportName::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        ModuleExportName::String(string) => ModuleExportName::String(string),
    })
}

fn substitute_type_parameter(
    parameter: TypeParameter,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeParameter> {
    Ok(TypeParameter {
        span: parameter.span,
        name: substitute_identifier(parameter.name, interpolations)?,
        constraint: parameter
            .constraint
            .map(|constraint| substitute_type_node(constraint, interpolations))
            .transpose()?,
        default: parameter
            .default
            .map(|default| substitute_type_node(default, interpolations))
            .transpose()?,
    })
}

fn substitute_parameter(
    parameter: Parameter,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Parameter> {
    if let Some(value) = take_single_interpolation(interpolations, parameter.span)? {
        return value_to_parameter(value, parameter.span);
    }
    Ok(Parameter {
        span: parameter.span,
        annotations: substitute_annotations(parameter.annotations, interpolations)?,
        pattern: substitute_binding_pattern(parameter.pattern, interpolations)?,
        type_node: parameter
            .type_node
            .map(|type_node| substitute_type_node(type_node, interpolations))
            .transpose()?,
        default_value: parameter
            .default_value
            .map(|value| substitute_expression(value, interpolations))
            .transpose()?,
        is_rest: parameter.is_rest,
        optional: parameter.optional,
        modifiers: parameter.modifiers,
    })
}

fn substitute_member_name(
    name: MemberName,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<MemberName> {
    Ok(match name {
        MemberName::Identifier(identifier) => {
            MemberName::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        MemberName::String(string) => MemberName::String(string),
        MemberName::Number { span, text } => MemberName::Number { span, text },
        MemberName::Computed(expression) => MemberName::Computed(Box::new(substitute_expression(
            *expression,
            interpolations,
        )?)),
    })
}

fn substitute_block(
    block: BlockStatement,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<BlockStatement> {
    Ok(BlockStatement {
        span: block.span,
        statements: substitute_statement_list(block.statements, interpolations)?,
    })
}

fn substitute_expression(
    expression: Expression,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Expression> {
    if let Some(value) = take_single_interpolation(interpolations, expression.span)? {
        return value_to_expression(value, expression.span);
    }
    let span = expression.span;
    let kind = match expression.kind {
        ExpressionKind::Identifier(identifier) => {
            ExpressionKind::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        ExpressionKind::IntLiteral(value) => ExpressionKind::IntLiteral(value),
        ExpressionKind::FloatLiteral(value) => ExpressionKind::FloatLiteral(value),
        ExpressionKind::StringLiteral(value) => ExpressionKind::StringLiteral(value),
        ExpressionKind::BooleanLiteral(value) => ExpressionKind::BooleanLiteral(value),
        ExpressionKind::NullLiteral => ExpressionKind::NullLiteral,
        ExpressionKind::UndefinedLiteral => ExpressionKind::UndefinedLiteral,
        ExpressionKind::This => ExpressionKind::This,
        ExpressionKind::Super => ExpressionKind::Super,
        ExpressionKind::ArrayLiteral(elements) => {
            ExpressionKind::ArrayLiteral(substitute_array_elements(elements, interpolations)?)
        }
        ExpressionKind::Parenthesized(inner) => {
            ExpressionKind::Parenthesized(Box::new(substitute_expression(*inner, interpolations)?))
        }
        ExpressionKind::Unary { operator, operand } => ExpressionKind::Unary {
            operator,
            operand: Box::new(substitute_expression(*operand, interpolations)?),
        },
        ExpressionKind::Update {
            operator,
            prefix,
            operand,
        } => ExpressionKind::Update {
            operator,
            prefix,
            operand: Box::new(substitute_expression(*operand, interpolations)?),
        },
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => ExpressionKind::Binary {
            left: Box::new(substitute_expression(*left, interpolations)?),
            operator,
            right: Box::new(substitute_expression(*right, interpolations)?),
        },
        ExpressionKind::InstanceOf { value, type_node } => ExpressionKind::InstanceOf {
            value: Box::new(substitute_expression(*value, interpolations)?),
            type_node: substitute_type_node(type_node, interpolations)?,
        },
        ExpressionKind::Conditional {
            condition,
            when_true,
            when_false,
        } => ExpressionKind::Conditional {
            condition: Box::new(substitute_expression(*condition, interpolations)?),
            when_true: Box::new(substitute_expression(*when_true, interpolations)?),
            when_false: Box::new(substitute_expression(*when_false, interpolations)?),
        },
        ExpressionKind::Assignment {
            target,
            operator,
            value,
        } => ExpressionKind::Assignment {
            target: Box::new(substitute_expression(*target, interpolations)?),
            operator,
            value: Box::new(substitute_expression(*value, interpolations)?),
        },
        ExpressionKind::Call {
            callee,
            type_arguments,
            arguments,
            trailing_closure,
            optional,
        } => ExpressionKind::Call {
            callee: Box::new(substitute_expression(*callee, interpolations)?),
            type_arguments: substitute_type_list(type_arguments, interpolations)?,
            arguments: substitute_call_arguments(arguments, interpolations)?,
            trailing_closure: trailing_closure
                .map(|closure| substitute_arrow_function(*closure, interpolations))
                .transpose()?
                .map(Box::new),
            optional,
        },
        ExpressionKind::Member {
            object,
            property,
            optional,
        } => ExpressionKind::Member {
            object: Box::new(substitute_expression(*object, interpolations)?),
            property: substitute_identifier(property, interpolations)?,
            optional,
        },
        ExpressionKind::Index {
            object,
            index,
            optional,
        } => ExpressionKind::Index {
            object: Box::new(substitute_expression(*object, interpolations)?),
            index: Box::new(substitute_expression(*index, interpolations)?),
            optional,
        },
        ExpressionKind::New {
            callee,
            type_arguments,
            arguments,
            trailing_closure,
        } => ExpressionKind::New {
            callee: Box::new(substitute_expression(*callee, interpolations)?),
            type_arguments: substitute_type_list(type_arguments, interpolations)?,
            arguments: substitute_call_arguments(arguments, interpolations)?,
            trailing_closure: trailing_closure
                .map(|closure| substitute_arrow_function(*closure, interpolations))
                .transpose()?
                .map(Box::new),
        },
        ExpressionKind::Await(inner) => {
            ExpressionKind::Await(Box::new(substitute_expression(*inner, interpolations)?))
        }
        ExpressionKind::Yield(yield_expression) => ExpressionKind::Yield(YieldExpression {
            span: yield_expression.span,
            delegate: yield_expression.delegate,
            argument: yield_expression
                .argument
                .map(|argument| substitute_expression(*argument, interpolations))
                .transpose()?
                .map(Box::new),
        }),
        ExpressionKind::Arrow(arrow) => {
            ExpressionKind::Arrow(Box::new(substitute_arrow_function(*arrow, interpolations)?))
        }
        ExpressionKind::Function(function) => ExpressionKind::Function(Box::new(
            substitute_function_expression(*function, interpolations)?,
        )),
        ExpressionKind::Class(class) => ExpressionKind::Class(Box::new(
            substitute_class_expression(*class, interpolations)?,
        )),
        ExpressionKind::Import(import) => ExpressionKind::Import(Box::new(ImportExpression {
            span: import.span,
            argument: Box::new(substitute_expression(*import.argument, interpolations)?),
        })),
        ExpressionKind::As {
            expression: inner,
            type_node,
        } => ExpressionKind::As {
            expression: Box::new(substitute_expression(*inner, interpolations)?),
            type_node: substitute_type_node(type_node, interpolations)?,
        },
        ExpressionKind::Match(match_expression) => ExpressionKind::Match(Box::new(
            substitute_match_expression(*match_expression, interpolations)?,
        )),
        ExpressionKind::Template(template) => ExpressionKind::Template(TemplateLiteral {
            span: template.span,
            quasis: template.quasis,
            expressions: template
                .expressions
                .into_iter()
                .map(|expression| substitute_expression(expression, interpolations))
                .collect::<MacroResult<Vec<_>>>()?,
        }),
        ExpressionKind::Quote(_) => {
            return Err(MacroError::new(
                span,
                "macro-unsupported",
                "nested quote expressions are not supported by macro V1",
            ));
        }
        ExpressionKind::Annotation(annotation) => ExpressionKind::Annotation(Box::new(
            substitute_annotation(*annotation, interpolations)?,
        )),
    };
    Ok(Expression { span, kind })
}

fn substitute_call_arguments(
    arguments: Vec<CallArgument>,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Vec<CallArgument>> {
    let mut result = Vec::with_capacity(arguments.len());
    for argument in arguments {
        match argument {
            CallArgument::Expression(expression) => {
                if let Some(value) = take_spread_interpolation(interpolations, expression.span)? {
                    let MacroValue::Array(values) = value else {
                        return Err(MacroError::new(
                            expression.span,
                            "macro-quote-interpolation",
                            "a spread quote interpolation requires an array of AST expressions",
                        ));
                    };
                    for value in values {
                        result.push(CallArgument::Expression(value_to_expression(
                            value,
                            expression.span,
                        )?));
                    }
                } else {
                    result.push(CallArgument::Expression(substitute_expression(
                        expression,
                        interpolations,
                    )?));
                }
            }
            CallArgument::Spread(spread) => result.push(CallArgument::Spread(SpreadElement {
                span: spread.span,
                argument: Box::new(substitute_expression(*spread.argument, interpolations)?),
            })),
        }
    }
    Ok(result)
}

fn substitute_array_elements(
    elements: Vec<ArrayElement>,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Vec<ArrayElement>> {
    let mut result = Vec::with_capacity(elements.len());
    for element in elements {
        match element {
            ArrayElement::Expression(expression) => {
                if let Some(value) = take_spread_interpolation(interpolations, expression.span)? {
                    let MacroValue::Array(values) = value else {
                        return Err(MacroError::new(
                            expression.span,
                            "macro-quote-interpolation",
                            "a spread quote interpolation requires an array of AST expressions",
                        ));
                    };
                    for value in values {
                        result.push(ArrayElement::Expression(value_to_expression(
                            value,
                            expression.span,
                        )?));
                    }
                } else {
                    result.push(ArrayElement::Expression(substitute_expression(
                        expression,
                        interpolations,
                    )?));
                }
            }
            ArrayElement::Spread(spread) => result.push(ArrayElement::Spread(SpreadElement {
                span: spread.span,
                argument: Box::new(substitute_expression(*spread.argument, interpolations)?),
            })),
            ArrayElement::Hole => result.push(ArrayElement::Hole),
        }
    }
    Ok(result)
}

fn substitute_arrow_function(
    arrow: ArrowFunctionExpression,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<ArrowFunctionExpression> {
    Ok(ArrowFunctionExpression {
        span: arrow.span,
        parameter_list_end: arrow.parameter_list_end,
        type_parameters: arrow
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        parameters: substitute_parameter_list(arrow.parameters, interpolations)?,
        return_type: arrow
            .return_type
            .map(|type_node| substitute_type_node(type_node, interpolations))
            .transpose()?,
        body: match arrow.body {
            ArrowFunctionBody::Block(block) => {
                ArrowFunctionBody::Block(substitute_block(block, interpolations)?)
            }
            ArrowFunctionBody::Expression(expression) => ArrowFunctionBody::Expression(Box::new(
                substitute_expression(*expression, interpolations)?,
            )),
        },
        is_async: arrow.is_async,
    })
}

fn substitute_function_expression(
    function: FunctionExpression,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<FunctionExpression> {
    Ok(FunctionExpression {
        span: function.span,
        type_parameters: function
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        parameters: substitute_parameter_list(function.parameters, interpolations)?,
        return_type: function
            .return_type
            .map(|type_node| substitute_type_node(type_node, interpolations))
            .transpose()?,
        body: substitute_block(function.body, interpolations)?,
        is_async: function.is_async,
    })
}

fn substitute_class_expression(
    class: ClassExpression,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<ClassExpression> {
    Ok(ClassExpression {
        span: class.span,
        name: class
            .name
            .map(|name| substitute_identifier(name, interpolations))
            .transpose()?,
        is_abstract: class.is_abstract,
        type_parameters: class
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        extends: match class.extends {
            Some(ClassHeritage::Type(type_node)) => Some(ClassHeritage::Type(
                substitute_type_node(type_node, interpolations)?,
            )),
            Some(ClassHeritage::Expression(expression)) => Some(ClassHeritage::Expression(
                substitute_expression(expression, interpolations)?,
            )),
            None => None,
        },
        implements: substitute_type_list(class.implements, interpolations)?,
        members: substitute_class_member_list(class.members, interpolations)?,
    })
}

fn substitute_match_expression(
    match_expression: MatchExpression,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<MatchExpression> {
    Ok(MatchExpression {
        span: match_expression.span,
        subject: Box::new(substitute_expression(
            *match_expression.subject,
            interpolations,
        )?),
        arms: match_expression
            .arms
            .into_iter()
            .map(|arm| {
                Ok(MatchArm {
                    span: arm.span,
                    pattern: substitute_pattern(arm.pattern, interpolations)?,
                    guard: arm
                        .guard
                        .map(|guard| substitute_expression(guard, interpolations))
                        .transpose()?,
                    body: match arm.body {
                        MatchArmBody::Expression(expression) => MatchArmBody::Expression(Box::new(
                            substitute_expression(*expression, interpolations)?,
                        )),
                        MatchArmBody::Block(block) => {
                            MatchArmBody::Block(substitute_block(block, interpolations)?)
                        }
                    },
                })
            })
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

fn substitute_type_node(
    type_node: TypeNode,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeNode> {
    if let Some(value) = take_single_interpolation(interpolations, type_node.span)? {
        return value_to_type_node(value, type_node.span);
    }
    let span = type_node.span;
    let kind = match type_node.kind {
        TypeNodeKind::Named { name, arguments } => TypeNodeKind::Named {
            name: substitute_identifier(name, interpolations)?,
            arguments: substitute_type_list(arguments, interpolations)?,
        },
        TypeNodeKind::Qualified { name, arguments } => TypeNodeKind::Qualified {
            name: substitute_entity_name(name, interpolations)?,
            arguments: substitute_type_list(arguments, interpolations)?,
        },
        TypeNodeKind::Infer { name, constraint } => TypeNodeKind::Infer {
            name: substitute_identifier(name, interpolations)?,
            constraint: constraint
                .map(|constraint| substitute_type_node(*constraint, interpolations))
                .transpose()?
                .map(Box::new),
        },
        TypeNodeKind::Wildcard => TypeNodeKind::Wildcard,
        TypeNodeKind::Literal(literal) => TypeNodeKind::Literal(literal),
        TypeNodeKind::TypeQuery(query) => TypeNodeKind::TypeQuery(TypeQuery {
            span: query.span,
            operand: match query.operand {
                TypeQueryOperand::EntityName(name) => {
                    TypeQueryOperand::EntityName(substitute_entity_name(name, interpolations)?)
                }
                TypeQueryOperand::Import(import) => TypeQueryOperand::Import(import),
            },
        }),
        TypeNodeKind::Array(inner) => {
            TypeNodeKind::Array(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => TypeNodeKind::IndexedAccess {
            object_type: Box::new(substitute_type_node(*object_type, interpolations)?),
            index_type: Box::new(substitute_type_node(*index_type, interpolations)?),
        },
        TypeNodeKind::Readonly(inner) => {
            TypeNodeKind::Readonly(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::Tuple(elements) => {
            TypeNodeKind::Tuple(substitute_type_list(elements, interpolations)?)
        }
        TypeNodeKind::Union(members) => {
            TypeNodeKind::Union(substitute_type_list(members, interpolations)?)
        }
        TypeNodeKind::Intersection(members) => {
            TypeNodeKind::Intersection(substitute_type_list(members, interpolations)?)
        }
        TypeNodeKind::Optional(inner) => {
            TypeNodeKind::Optional(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::Rest(inner) => {
            TypeNodeKind::Rest(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::NamedTupleElement {
            name,
            optional,
            type_node,
        } => TypeNodeKind::NamedTupleElement {
            name: substitute_identifier(name, interpolations)?,
            optional,
            type_node: Box::new(substitute_type_node(*type_node, interpolations)?),
        },
        TypeNodeKind::Parenthesized(inner) => {
            TypeNodeKind::Parenthesized(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::Function(function) => {
            TypeNodeKind::Function(substitute_type_function(function, interpolations)?)
        }
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => TypeNodeKind::Conditional {
            check_type: Box::new(substitute_type_node(*check_type, interpolations)?),
            extends_type: Box::new(substitute_type_node(*extends_type, interpolations)?),
            true_type: Box::new(substitute_type_node(*true_type, interpolations)?),
            false_type: Box::new(substitute_type_node(*false_type, interpolations)?),
        },
        TypeNodeKind::Comparison {
            left,
            operator,
            right,
        } => TypeNodeKind::Comparison {
            left: Box::new(substitute_type_node(*left, interpolations)?),
            operator,
            right: Box::new(substitute_type_node(*right, interpolations)?),
        },
        TypeNodeKind::Object(object) => TypeNodeKind::Object(TypeObject {
            members: object
                .members
                .into_iter()
                .map(|member| substitute_type_member(member, interpolations))
                .collect::<MacroResult<Vec<_>>>()?,
        }),
        TypeNodeKind::Mapped(mapped) => TypeNodeKind::Mapped(TypeMapped {
            type_parameter: substitute_identifier(mapped.type_parameter, interpolations)?,
            constraint: Box::new(substitute_type_node(*mapped.constraint, interpolations)?),
            name_type: mapped
                .name_type
                .map(|name_type| substitute_type_node(*name_type, interpolations))
                .transpose()?
                .map(Box::new),
            value_type: Box::new(substitute_type_node(*mapped.value_type, interpolations)?),
            optional: mapped.optional,
            readonly: mapped.readonly,
        }),
        TypeNodeKind::TemplateLiteral(template) => {
            TypeNodeKind::TemplateLiteral(TemplateLiteralType {
                quasis: template.quasis,
                types: substitute_type_list(template.types, interpolations)?,
            })
        }
        TypeNodeKind::Match(type_match) => TypeNodeKind::Match(substitute_type_match_expression(
            type_match,
            interpolations,
        )?),
    };
    Ok(TypeNode { span, kind })
}

fn substitute_type_function(
    function: TypeFunction,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeFunction> {
    Ok(TypeFunction {
        type_parameters: function
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        parameters: function
            .parameters
            .into_iter()
            .map(|parameter| {
                Ok(TypeFunctionParameter {
                    span: parameter.span,
                    name: parameter
                        .name
                        .map(|name| substitute_identifier(name, interpolations))
                        .transpose()?,
                    type_node: substitute_type_node(parameter.type_node, interpolations)?,
                    optional: parameter.optional,
                    is_rest: parameter.is_rest,
                })
            })
            .collect::<MacroResult<Vec<_>>>()?,
        type_node: Box::new(substitute_type_node(*function.type_node, interpolations)?),
        is_construct: function.is_construct,
    })
}

fn substitute_type_member(
    member: TypeMember,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeMember> {
    let kind = match member.kind {
        TypeMemberKind::Property(property) => TypeMemberKind::Property(TypePropertySignature {
            span: property.span,
            readonly: property.readonly,
            name: substitute_type_member_name(property.name, interpolations)?,
            optional: property.optional,
            type_node: substitute_type_node(property.type_node, interpolations)?,
        }),
        TypeMemberKind::Method(method) => {
            TypeMemberKind::Method(substitute_type_method_signature(method, interpolations)?)
        }
        TypeMemberKind::Getter(method) => {
            TypeMemberKind::Getter(substitute_type_method_signature(method, interpolations)?)
        }
        TypeMemberKind::Setter(method) => {
            TypeMemberKind::Setter(substitute_type_method_signature(method, interpolations)?)
        }
        TypeMemberKind::IndexSignature(signature) => {
            TypeMemberKind::IndexSignature(IndexSignatureDeclaration {
                span: signature.span,
                readonly: signature.readonly,
                parameter_name: substitute_identifier(signature.parameter_name, interpolations)?,
                parameter_type: substitute_type_node(signature.parameter_type, interpolations)?,
                type_node: substitute_type_node(signature.type_node, interpolations)?,
            })
        }
        TypeMemberKind::CallSignature(function) => {
            TypeMemberKind::CallSignature(substitute_type_function(function, interpolations)?)
        }
        TypeMemberKind::ConstructSignature(function) => {
            TypeMemberKind::ConstructSignature(substitute_type_function(function, interpolations)?)
        }
    };
    Ok(TypeMember {
        span: member.span,
        kind,
    })
}

fn substitute_type_method_signature(
    method: TypeMethodSignature,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeMethodSignature> {
    Ok(TypeMethodSignature {
        span: method.span,
        name: substitute_type_member_name(method.name, interpolations)?,
        optional: method.optional,
        type_parameters: method
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        parameters: method
            .parameters
            .into_iter()
            .map(|parameter| {
                Ok(TypeFunctionParameter {
                    span: parameter.span,
                    name: parameter
                        .name
                        .map(|name| substitute_identifier(name, interpolations))
                        .transpose()?,
                    type_node: substitute_type_node(parameter.type_node, interpolations)?,
                    optional: parameter.optional,
                    is_rest: parameter.is_rest,
                })
            })
            .collect::<MacroResult<Vec<_>>>()?,
        return_type: method
            .return_type
            .map(|type_node| substitute_type_node(type_node, interpolations))
            .transpose()?,
    })
}

fn substitute_type_member_name(
    name: TypeMemberName,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeMemberName> {
    Ok(match name {
        TypeMemberName::Identifier(identifier) => {
            TypeMemberName::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        TypeMemberName::String(string) => TypeMemberName::String(string),
        TypeMemberName::Number { span, text } => TypeMemberName::Number { span, text },
    })
}

fn substitute_type_match_expression(
    type_match: TypeMatchExpression,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeMatchExpression> {
    Ok(TypeMatchExpression {
        span: type_match.span,
        subject: Box::new(substitute_type_node(*type_match.subject, interpolations)?),
        arms: type_match
            .arms
            .into_iter()
            .map(|arm| {
                Ok(TypeMatchArm {
                    span: arm.span,
                    pattern: substitute_type_node(arm.pattern, interpolations)?,
                    guard: arm
                        .guard
                        .map(|guard| substitute_type_node(guard, interpolations))
                        .transpose()?,
                    body: match arm.body {
                        TypeMatchArmBody::Type(type_node) => {
                            TypeMatchArmBody::Type(substitute_type_node(type_node, interpolations)?)
                        }
                        TypeMatchArmBody::Block(block) => TypeMatchArmBody::Block(
                            substitute_type_match_block(block, interpolations)?,
                        ),
                    },
                })
            })
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

fn substitute_type_match_block(
    block: TypeMatchBlock,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeMatchBlock> {
    Ok(TypeMatchBlock {
        span: block.span,
        statements: block
            .statements
            .into_iter()
            .map(|statement| match statement {
                TypeMatchBlockStatement::Yield { span, type_node } => {
                    Ok(TypeMatchBlockStatement::Yield {
                        span,
                        type_node: substitute_type_node(type_node, interpolations)?,
                    })
                }
                TypeMatchBlockStatement::Return { span, type_node } => {
                    Ok(TypeMatchBlockStatement::Return {
                        span,
                        type_node: substitute_type_node(type_node, interpolations)?,
                    })
                }
                TypeMatchBlockStatement::Expression {
                    span,
                    type_node,
                    has_semicolon,
                } => Ok(TypeMatchBlockStatement::Expression {
                    span,
                    type_node: substitute_type_node(type_node, interpolations)?,
                    has_semicolon,
                }),
            })
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

fn substitute_pattern(
    pattern: Pattern,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Pattern> {
    if let Some(value) = take_single_interpolation(interpolations, pattern.span)? {
        return value_to_pattern(value, pattern.span);
    }
    let kind = match pattern.kind {
        PatternKind::Wildcard => PatternKind::Wildcard,
        PatternKind::Hole => PatternKind::Hole,
        PatternKind::Binding(identifier) => {
            PatternKind::Binding(substitute_identifier(identifier, interpolations)?)
        }
        PatternKind::Literal(literal) => PatternKind::Literal(literal),
        PatternKind::FloatConstant(identifier) => {
            PatternKind::FloatConstant(substitute_identifier(identifier, interpolations)?)
        }
        PatternKind::Type { binding, type_node } => PatternKind::Type {
            binding: binding
                .map(|binding| substitute_identifier(binding, interpolations))
                .transpose()?,
            type_node: substitute_type_node(type_node, interpolations)?,
        },
        PatternKind::Or(patterns) => PatternKind::Or(
            patterns
                .into_iter()
                .map(|pattern| substitute_pattern(pattern, interpolations))
                .collect::<MacroResult<Vec<_>>>()?,
        ),
        PatternKind::Array(array) => PatternKind::Array(ArrayPattern {
            span: array.span,
            elements: array
                .elements
                .into_iter()
                .map(|pattern| substitute_pattern(pattern, interpolations))
                .collect::<MacroResult<Vec<_>>>()?,
        }),
        PatternKind::Enum {
            name,
            member,
            payload,
        } => PatternKind::Enum {
            name: substitute_entity_name(name, interpolations)?,
            member: substitute_identifier(member, interpolations)?,
            payload: payload
                .map(|payload| {
                    payload
                        .into_iter()
                        .map(|pattern| substitute_pattern(pattern, interpolations))
                        .collect::<MacroResult<Vec<_>>>()
                })
                .transpose()?,
        },
        PatternKind::Rest(inner) => {
            PatternKind::Rest(Box::new(substitute_pattern(*inner, interpolations)?))
        }
    };
    Ok(Pattern {
        span: pattern.span,
        kind,
    })
}

#[cfg(test)]
mod semantic_type_tests {
    use super::{node_matches_type_name, MacroNode};

    #[test]
    fn semantic_type_is_not_a_type_node_category() {
        let type_node = crate::parser::parse_type_fragment("String").expect("type syntax");
        let node = MacroNode::Type(Box::new(type_node));

        assert_eq!(node.syntax_kind().as_str(), "TypeReference");
        assert!(node_matches_type_name(&node, "TypeNode"));
        assert!(node_matches_type_name(&node, "TypeReference"));
        assert!(!node_matches_type_name(&node, "Type"));
    }
}
