use crate::annotations::{AnnotationSemantics, BuiltinMacro};
use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::project::{
    GlobalInterfaceExtension, LinkedExport, LinkedImport, LinkedImportEnvironment, LinkedModule,
    LinkedNamespace, LinkedNamespaceImport, LinkedType, LinkedValue,
};
use crate::span::Span;
use crate::stdlib;
use crate::target::{CompilationTarget, FilteredSource};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

mod type_keys;

pub(crate) use type_keys::{
    alpha_normalized_type_key_for_parameters, alpha_normalized_type_node,
    alpha_normalized_type_parameter_key, entity_name_key, std_type_node, type_key,
};

const BUILTIN_TYPES: &[(&str, usize, usize)] = &[
    ("unknown", 0, 0),
    ("never", 0, 0),
    ("void", 0, 0),
    ("null", 0, 0),
    ("undefined", 0, 0),
    ("Number", 0, 0),
    ("String", 0, 0),
    ("Boolean", 0, 0),
    ("BigInt", 0, 0),
    ("Symbol", 0, 0),
    ("Object", 0, 0),
];

fn standard_type_utility_name(name: &str) -> Option<&'static str> {
    let export = stdlib::export_by_name(name)?;
    matches!(
        export.name,
        "Awaited" | "AwaitedError" | "Constructor" | "InstanceType" | "ConstructorParameters"
    )
    .then_some(export.name)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub diagnostics: Vec<Diagnostic>,
}

pub fn resolve(source_file: &SourceFile) -> Resolution {
    resolve_with_target(source_file, CompilationTarget::default())
}

pub fn resolve_with_target(source_file: &SourceFile, target: CompilationTarget) -> Resolution {
    let filtered = crate::target::filter_source_file(source_file, target);
    resolve_filtered(&filtered)
}

pub(crate) fn resolve_filtered(filtered: &FilteredSource) -> Resolution {
    resolve_filtered_with_imports_and_globals(filtered, None, &[], None)
}

pub(crate) fn resolve_filtered_with_imports_and_globals(
    filtered: &FilteredSource,
    linked_imports: Option<LinkedImportEnvironment>,
    global_extensions: &[GlobalInterfaceExtension],
    current_module: Option<&Path>,
) -> Resolution {
    let mut resolver = Resolver::new(filtered.unavailable_functions.clone(), filtered.target);
    resolver.linked_imports = linked_imports;
    resolver.global_extensions = global_extensions.to_vec();
    resolver.current_module = current_module.map(Path::to_path_buf);
    resolver.diagnostics.extend(filtered.diagnostics.clone());
    resolver.resolve_source_file(&filtered.source_file);
    Resolution {
        diagnostics: resolver.diagnostics,
    }
}

pub fn resolve_source(source: &str) -> Result<SourceFile, Vec<Diagnostic>> {
    let source_file = crate::expand(source)?;
    let resolution = resolve(&source_file);
    if resolution.diagnostics.is_empty() {
        Ok(source_file)
    } else {
        Err(resolution.diagnostics)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BindingKind {
    Let,
    Const,
    Function,
    Class,
    Enum,
    Namespace,
    Annotation,
    Parameter,
    Import,
    Builtin,
}

impl BindingKind {
    fn is_assignable(self) -> bool {
        matches!(self, Self::Let | Self::Parameter)
    }
}

#[derive(Debug, Clone, Copy)]
struct Binding {
    kind: BindingKind,
    initialized: bool,
    scope_id: usize,
    type_id: Option<usize>,
    constructible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypeBindingKind {
    Class,
    Interface,
    Enum,
    TypeAlias,
    Namespace,
    Annotation,
    Import,
}

#[derive(Debug, Clone)]
struct TypeBinding {
    span: Span,
    kind: TypeBindingKind,
    arity: Option<TypeArity>,
    canonical: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
struct UnresolvedTypeReference {
    declaration: Span,
    name: String,
    arguments: Vec<usize>,
}

#[derive(Debug, Clone)]
enum NamespaceValueDeclaration {
    Function(Box<FunctionDeclaration>),
    Class {
        canonical: String,
    },
    Enum {
        canonical: String,
    },
    Variable {
        type_node: Option<TypeNode>,
        initializer: Option<Expression>,
    },
    Expression(Expression),
}

#[derive(Debug, Clone)]
struct QualifiedValue {
    kind: BindingKind,
    exported: bool,
    constructible: bool,
    span: Span,
    declaration: Option<NamespaceValueDeclaration>,
    type_id: Option<usize>,
}

#[derive(Debug, Clone)]
struct StdNamespaceImport {
    specifier: String,
    exports: &'static [stdlib::StdExport],
    has_value: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TypeArity {
    required: usize,
    total: usize,
}

impl TypeArity {
    fn accepts(self, arguments: usize) -> bool {
        self.required <= arguments && arguments <= self.total
    }
}

fn linked_type_arity(ty: &LinkedType) -> Option<TypeArity> {
    ty.arity()
        .map(|(required, total)| TypeArity { required, total })
}

fn export_span(export: &LinkedExport) -> Span {
    match &export.value {
        Some(LinkedValue::Function(function)) => function.name.span,
        Some(LinkedValue::Class { declaration, .. }) => declaration.name.span,
        Some(LinkedValue::Enum { declaration, .. }) => declaration.name.span,
        Some(LinkedValue::Annotation(annotation)) => annotation.declaration.name.span,
        Some(LinkedValue::Macro(macro_declaration)) => macro_declaration.name.span,
        Some(LinkedValue::Variable {
            type_node,
            initializer,
            ..
        }) => type_node
            .as_ref()
            .map(|type_node| type_node.span)
            .or_else(|| initializer.as_ref().map(|expression| expression.span))
            .unwrap_or_else(|| Span::empty(0)),
        Some(LinkedValue::Expression(expression)) => expression.span,
        Some(LinkedValue::Namespace) | None => match &export.ty {
            Some(LinkedType::Class { declaration, .. }) => declaration.name.span,
            Some(LinkedType::Interface { declaration, .. }) => declaration.name.span,
            Some(LinkedType::Enum { declaration, .. }) => declaration.name.span,
            Some(LinkedType::TypeAlias { declaration, .. }) => declaration.name.span,
            Some(LinkedType::Namespace(_)) | None => Span::empty(0),
        },
    }
}

fn type_declarations_merge(existing: TypeBindingKind, incoming: TypeBindingKind) -> bool {
    matches!(
        (existing, incoming),
        (TypeBindingKind::Interface, TypeBindingKind::Interface)
            | (TypeBindingKind::Class, TypeBindingKind::Interface)
            | (TypeBindingKind::Interface, TypeBindingKind::Class)
            | (TypeBindingKind::Namespace, TypeBindingKind::Namespace)
            | (TypeBindingKind::Namespace, TypeBindingKind::Class)
            | (TypeBindingKind::Class, TypeBindingKind::Namespace)
            | (TypeBindingKind::Annotation, TypeBindingKind::Annotation)
            | (TypeBindingKind::Namespace, TypeBindingKind::Enum)
            | (TypeBindingKind::Enum, TypeBindingKind::Namespace)
    )
}

fn value_declarations_merge(existing: BindingKind, incoming: BindingKind) -> bool {
    matches!(
        (existing, incoming),
        (BindingKind::Function, BindingKind::Function)
            | (
                BindingKind::Namespace,
                BindingKind::Namespace
                    | BindingKind::Class
                    | BindingKind::Function
                    | BindingKind::Enum
            )
            | (
                BindingKind::Class | BindingKind::Function | BindingKind::Enum,
                BindingKind::Namespace
            )
    )
}

fn namespace_value_kinds_conflict(existing: BindingKind, incoming: BindingKind) -> bool {
    if existing == incoming {
        return !matches!(existing, BindingKind::Function | BindingKind::Namespace);
    }
    !value_declarations_merge(existing, incoming)
}

fn binding_kind_label(kind: BindingKind) -> &'static str {
    match kind {
        BindingKind::Let => "let",
        BindingKind::Const => "const",
        BindingKind::Function => "function",
        BindingKind::Class => "class",
        BindingKind::Enum => "enum",
        BindingKind::Namespace => "namespace",
        BindingKind::Annotation => "annotation",
        BindingKind::Parameter => "parameter",
        BindingKind::Import => "import",
        BindingKind::Builtin => "built-in",
    }
}

#[derive(Debug, Clone)]
enum StaticType {
    Unknown,
    Never,
    Void,
    Object,
    Function {
        signatures: Vec<StaticFunctionSignature>,
    },
    Tuple(Vec<usize>),
    ReadonlyTuple(Vec<usize>),
    Array(usize),
    ReadonlyArray(usize),
    Promise {
        value: usize,
        error: usize,
    },
    Class(String),
    GenericClass {
        name: String,
        arguments: Vec<usize>,
    },
    Interface(String),
    GenericInterface {
        name: String,
        arguments: Vec<usize>,
    },
    Intersection(Vec<usize>),
    Union(Vec<usize>),
    Boolean,
    Number,
    String,
    BigInt,
    Symbol,
    Null,
    Undefined,
    Literal(StaticLiteral),
    Enum(String),
    GenericEnum {
        name: String,
        arguments: Vec<usize>,
    },
}

#[derive(Debug, Clone)]
struct StaticFunctionSignature {
    parameters: Vec<StaticFunctionParameter>,
    return_type: usize,
    is_construct: bool,
    constructor_owner: Option<String>,
}

#[derive(Debug, Clone)]
struct StaticFunctionParameter {
    type_id: usize,
    optional: bool,
    is_rest: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum StaticLiteral {
    Number(String),
    String(String),
    Boolean(bool),
    BigInt(String),
}

impl StaticLiteral {
    fn primitive(&self) -> StaticType {
        match self {
            Self::Number(_) => StaticType::Number,
            Self::String(_) => StaticType::String,
            Self::Boolean(_) => StaticType::Boolean,
            Self::BigInt(_) => StaticType::BigInt,
        }
    }

    fn key(&self) -> String {
        match self {
            Self::Number(value) => format!("number-literal({value})"),
            Self::String(value) => format!("string-literal({value:?})"),
            Self::Boolean(value) => format!("boolean-literal({value})"),
            Self::BigInt(value) => format!("bigint-literal({value})"),
        }
    }
}

fn builtin_member_receiver_name(static_type: &StaticType) -> Option<&'static str> {
    match static_type {
        StaticType::Object => Some("Object"),
        StaticType::Number | StaticType::Literal(StaticLiteral::Number(_)) => Some("Number"),
        StaticType::String | StaticType::Literal(StaticLiteral::String(_)) => Some("String"),
        StaticType::Boolean | StaticType::Literal(StaticLiteral::Boolean(_)) => Some("Boolean"),
        StaticType::BigInt | StaticType::Literal(StaticLiteral::BigInt(_)) => Some("BigInt"),
        StaticType::Symbol => Some("Symbol"),
        _ => None,
    }
}

fn normalized_number_literal(value: &str) -> String {
    let normalized = value.replace('_', "");
    normalized
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .map(|value| {
            if value == 0.0 {
                "0.0".to_owned()
            } else {
                format!("{value:?}")
            }
        })
        .unwrap_or(normalized)
}

fn normalized_bigint_literal(value: &str) -> String {
    value.replace('_', "")
}

fn static_literal_from_type_literal(literal: &TypeLiteral) -> Option<StaticType> {
    Some(match literal {
        TypeLiteral::String(value) => {
            StaticType::Literal(StaticLiteral::String(value.value.clone()))
        }
        TypeLiteral::Number(value) => {
            StaticType::Literal(StaticLiteral::Number(normalized_number_literal(value)))
        }
        TypeLiteral::BigInt(value) => {
            StaticType::Literal(StaticLiteral::BigInt(normalized_bigint_literal(value)))
        }
        TypeLiteral::Boolean(value) => StaticType::Literal(StaticLiteral::Boolean(*value)),
        TypeLiteral::Null => StaticType::Null,
        TypeLiteral::Undefined => StaticType::Undefined,
    })
}

#[derive(Debug, Clone, Copy)]
enum TypeEvaluationFlow {
    Value(usize),
    Return(usize),
    FallsThrough,
}

#[derive(Debug, Clone, Default)]
struct MatchValueInfo {
    values: Vec<usize>,
    exits: bool,
    missing: bool,
    unknown: bool,
    missing_span: Option<Span>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemberAccess {
    Public,
    Protected,
    Private,
}

impl MemberAccess {
    fn from_modifier(access: Option<AccessModifier>) -> Self {
        match access {
            Some(AccessModifier::Private) => Self::Private,
            Some(AccessModifier::Protected) => Self::Protected,
            Some(AccessModifier::Public) | None => Self::Public,
        }
    }

    fn is_public(self) -> bool {
        self == Self::Public
    }
}

#[derive(Debug, Clone, Default)]
struct ClassInfo {
    readonly_fields: HashSet<String>,
    static_readonly_fields: HashSet<String>,
    bases: Vec<String>,
    base_types: Vec<TypeNode>,
    type_parameters: Vec<TypeParameter>,
    implemented_interfaces: Vec<String>,
    implemented_interface_types: Vec<TypeNode>,
    implemented_std_interfaces: Vec<String>,
    instance_members: HashSet<String>,
    static_members: HashSet<String>,
    instance_access: HashMap<String, MemberAccess>,
    static_access: HashMap<String, MemberAccess>,
    instance_properties: HashMap<String, PropertyContract>,
    static_properties: HashMap<String, PropertyContract>,
    instance_methods: HashMap<String, Vec<CallableContract>>,
    static_methods: HashMap<String, Vec<CallableContract>>,
    constructors: Vec<CallableContract>,
    constructor_access: Option<MemberAccess>,
    constructor_signatures: Vec<FunctionSignature>,
    is_abstract: bool,
}

#[derive(Debug, Clone, Default)]
struct EnumInfo {
    standard_name: Option<&'static str>,
    members: HashSet<String>,
    payload_arities: HashMap<String, usize>,
    payload_fields: HashMap<String, Vec<TypeNode>>,
    transparent_types: Vec<TypeNode>,
    type_parameters: Vec<TypeParameter>,
    type_parameter_names: Vec<String>,
}

impl EnumInfo {
    fn from_std(
        standard_name: &'static str,
        members: &'static [stdlib::StdEnumMember],
        type_parameter_names: &'static [&'static str],
    ) -> Self {
        Self {
            standard_name: Some(standard_name),
            members: members
                .iter()
                .map(|member| member.name.to_owned())
                .collect(),
            payload_arities: members
                .iter()
                .filter(|member| member.kind == stdlib::StdEnumMemberKind::Tagged)
                .map(|member| (member.name.to_owned(), member.fields.len()))
                .collect(),
            payload_fields: members
                .iter()
                .filter(|member| member.kind == stdlib::StdEnumMemberKind::Tagged)
                .map(|member| {
                    (
                        member.name.to_owned(),
                        member
                            .fields
                            .iter()
                            .filter_map(|field| std_type_node(field.type_name))
                            .collect(),
                    )
                })
                .collect(),
            transparent_types: members
                .iter()
                .filter(|member| member.kind == stdlib::StdEnumMemberKind::Transparent)
                .filter_map(|member| member.type_name.and_then(std_type_node))
                .collect(),
            type_parameters: type_parameter_names
                .iter()
                .map(|name| TypeParameter {
                    span: Span::empty(0),
                    name: Identifier {
                        span: Span::empty(0),
                        name: (*name).to_owned(),
                    },
                    constraint: None,
                    default: None,
                })
                .collect(),
            type_parameter_names: type_parameter_names
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
        }
    }
}

#[derive(Debug, Clone)]
enum MatchDomain {
    Boolean,
    Empty,
    Enum {
        name: String,
        members: HashSet<String>,
    },
    Tuple {
        label: String,
        elements: Vec<MatchDomain>,
    },
    Open {
        label: String,
    },
}

#[derive(Debug, Clone)]
enum PayloadDomain {
    Boolean,
    Enum { members: HashSet<String> },
    Tuple(Vec<PayloadDomain>),
}

#[derive(Debug, Clone, Default)]
struct InterfaceContract {
    required_members: HashSet<String>,
    bases: Vec<String>,
    base_types: Vec<TypeNode>,
    type_parameters: Vec<TypeParameter>,
    properties: HashMap<String, PropertyContract>,
    static_properties: HashMap<String, PropertyContract>,
    methods: HashMap<String, Vec<CallableContract>>,
    static_methods: HashMap<String, Vec<CallableContract>>,
    default_methods: HashMap<String, Vec<CallableContract>>,
    call_signatures: Vec<CallableContract>,
    construct_signatures: Vec<CallableContract>,
    unsupported: bool,
}

#[derive(Debug, Clone, Default)]
struct TransparentInterface {
    type_parameters: Vec<TypeParameter>,
    constraints: Vec<TypeNode>,
}

#[derive(Debug, Clone)]
struct OverrideMember {
    owner: String,
    contract: ClassMemberContract,
    access: MemberAccess,
}

#[derive(Debug, Clone)]
enum OverrideLookup {
    Found(OverrideMember),
    NotFound,
    StaticMismatch,
    Unknown,
}

#[derive(Debug, Clone)]
struct ClassContext {
    name: String,
    readonly_initialization: bool,
    is_static: bool,
    is_constructor: bool,
}

#[derive(Debug, Clone)]
struct KnownReceiver {
    class_name: String,
    class_arguments: Vec<usize>,
    is_static: bool,
    instance_class: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PropertyContract {
    span: Span,
    type_node: Option<TypeNode>,
    initializer: Option<Expression>,
    readonly: bool,
    optional: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CallableContract {
    span: Span,
    access: MemberAccess,
    type_parameters: Vec<TypeParameter>,
    parameters: Vec<ParameterContract>,
    return_type: Option<TypeNode>,
    inferred_return_type: Option<usize>,
    optional: bool,
    is_async: bool,
    is_construct: bool,
}

#[derive(Debug, Clone)]
struct StaticProtocolSignature {
    parameters: Vec<usize>,
    return_type: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParameterContract {
    span: Span,
    type_node: Option<TypeNode>,
    optional: bool,
    is_rest: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FunctionSignature {
    type_parameters: Vec<String>,
    parameters: Vec<ParameterSignature>,
}

#[derive(Debug, Clone, Eq)]
struct ParameterSignature {
    optional: bool,
    is_rest: bool,
    type_key: Option<String>,
    type_kind: ParameterTypeKind,
    type_node: Option<TypeNode>,
}

impl PartialEq for ParameterSignature {
    fn eq(&self, other: &Self) -> bool {
        self.optional == other.optional
            && self.is_rest == other.is_rest
            && self.type_key == other.type_key
            && self.type_kind == other.type_kind
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParameterTypeKind {
    Any,
    Named(String),
    Number,
    String,
    Boolean,
    BigInt,
    Symbol,
    Array(Box<ParameterTypeKind>),
    ReadonlyArray(Box<ParameterTypeKind>),
    Promise {
        value: Box<ParameterTypeKind>,
        error: Box<ParameterTypeKind>,
    },
    Intersection(Vec<ParameterTypeKind>),
    Tuple(Vec<ParameterTypeKind>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SignatureCompatibility {
    Accepted,
    Mismatch(usize),
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypeParameterVariance {
    Covariant,
    Contravariant,
    Invariant,
    Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VariancePolarity {
    Covariant,
    Contravariant,
}

impl VariancePolarity {
    fn flip(self) -> Self {
        match self {
            Self::Covariant => Self::Contravariant,
            Self::Contravariant => Self::Covariant,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct VarianceWalk {
    covariant: bool,
    contravariant: bool,
}

impl VarianceWalk {
    fn observe(&mut self, polarity: VariancePolarity) {
        match polarity {
            VariancePolarity::Covariant => self.covariant = true,
            VariancePolarity::Contravariant => self.contravariant = true,
        }
    }

    fn observe_invariant(&mut self) {
        self.covariant = true;
        self.contravariant = true;
    }

    fn found(&self) -> bool {
        self.covariant || self.contravariant
    }

    fn finish(self) -> TypeParameterVariance {
        match (self.covariant, self.contravariant) {
            (true, false) => TypeParameterVariance::Covariant,
            (false, true) => TypeParameterVariance::Contravariant,
            (true, true) => TypeParameterVariance::Invariant,
            (false, false) => TypeParameterVariance::Absent,
        }
    }
}

#[derive(Debug, Clone)]
enum SpreadExpansion {
    Exact(Vec<usize>),
    Sequence(usize),
    Unknown,
    Invalid(usize),
}

#[derive(Debug, Clone, Copy)]
enum ArrayLiteralEntry<'a> {
    Expression(&'a Expression),
    Type { type_id: usize, span: Span },
    Hole(Span),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContractCompatibility {
    Compatible,
    Mismatch,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverrideContractStatus {
    Compatible,
    GenericMismatch,
    SignatureMismatch,
    Unknown,
}

#[derive(Debug, Clone)]
enum ClassMemberContract {
    Property(Box<PropertyContract>),
    Method(Vec<CallableContract>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DisposeSupport {
    Sync,
    Async,
    Mixed,
    Invalid,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IterationSemantics {
    Sync,
    Async,
    Mixed,
}

#[derive(Debug, Clone, Copy)]
struct IterationElement {
    element_type: usize,
    semantics: IterationSemantics,
    error_type: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ForOfFailure {
    NotIterable,
    Asynchronous,
}

struct Scope {
    id: usize,
    is_function_boundary: bool,
    values: HashMap<String, Binding>,
    types: HashMap<String, TypeBinding>,
    type_only_imports: HashSet<String>,
    unresolved_value_types: HashMap<String, UnresolvedTypeReference>,
    type_aliases: HashMap<String, TypeAliasDeclaration>,
    generic_type_parameters: HashMap<String, Vec<TypeParameter>>,
    type_parameters: HashSet<String>,
    function_overloads: HashMap<String, Vec<FunctionSignature>>,
    function_contracts: HashMap<String, Vec<CallableContract>>,
}

#[derive(Debug, Clone, Copy)]
struct Context {
    returns_allowed: bool,
    return_value_required: bool,
    return_type: Option<usize>,
    return_promise_type: Option<usize>,
    generator_yield: Option<usize>,
    await_allowed: bool,
    this_allowed: bool,
    super_allowed: bool,
    break_allowed: bool,
    continue_allowed: bool,
    catch_depth: usize,
}

#[derive(Debug, Clone)]
struct PromiseEffectFrame {
    span: Span,
    declared_error: Option<usize>,
    inferred_errors: Vec<usize>,
    caught_errors: Vec<usize>,
    pending_release_errors: Vec<usize>,
    caught_release_errors: Vec<usize>,
}

#[derive(Debug, Clone)]
struct CatchHandler {
    catch_all: bool,
    types: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
struct CatchScope {
    handlers: Vec<CatchHandler>,
    seen_errors: Vec<usize>,
    unknown_errors: bool,
}

struct Resolver {
    diagnostics: Vec<Diagnostic>,
    scopes: Vec<Scope>,
    import_type_query_names: HashMap<String, String>,
    import_type_query_aliases: HashMap<String, TypeAliasDeclaration>,
    contexts: Vec<Context>,
    class_contexts: Vec<ClassContext>,
    classes: HashMap<String, ClassInfo>,
    class_definitions: HashSet<String>,
    enums: HashMap<String, EnumInfo>,
    interfaces: HashMap<String, InterfaceContract>,
    transparent_interfaces: HashMap<String, TransparentInterface>,
    annotation_semantics: AnnotationSemantics,
    qualified_types: HashMap<String, TypeBinding>,
    qualified_type_aliases: HashMap<String, TypeAliasDeclaration>,
    qualified_type_exports: HashMap<String, bool>,
    namespace_members: HashMap<String, HashMap<String, QualifiedValue>>,
    std_namespaces: HashMap<String, StdNamespaceImport>,
    linked_imports: Option<LinkedImportEnvironment>,
    global_extensions: Vec<GlobalInterfaceExtension>,
    current_module: Option<PathBuf>,
    injected_global_interface_spans: HashSet<Span>,
    registered_linked_modules: HashSet<PathBuf>,
    type_only_import_names: HashSet<String>,
    type_only_namespaces: HashSet<String>,
    readonly_namespace_roots: HashSet<String>,
    namespace_path: Vec<String>,
    types: Vec<StaticType>,
    expression_static_types: HashMap<(usize, usize), usize>,
    inferred_types: Vec<HashSet<String>>,
    local_type_aliases: Vec<HashMap<String, TypeAliasDeclaration>>,
    type_computations: HashMap<String, InterfaceDeclaration>,
    type_computation_cache: HashMap<String, Option<usize>>,
    type_computation_depth: usize,
    reported_match_value_errors: HashSet<(usize, usize)>,
    reported_match_result_errors: HashSet<(usize, usize)>,
    reported_operator_errors: HashSet<(usize, usize)>,
    reported_indexed_access_errors: HashSet<(usize, usize, &'static str)>,
    reported_expression_errors: HashSet<(usize, usize, &'static str)>,
    reported_call_errors: HashSet<(usize, usize, &'static str)>,
    reported_type_match_instances: HashSet<(usize, usize, usize)>,
    match_value_cache: HashMap<(usize, usize), MatchValueInfo>,
    arrow_return_overrides: HashMap<(usize, usize), usize>,
    promise_effects: Vec<PromiseEffectFrame>,
    catch_scopes: Vec<CatchScope>,
    next_scope_id: usize,
    unavailable_functions: HashSet<String>,
    target: CompilationTarget,
}

impl Resolver {
    fn new(unavailable_functions: HashSet<String>, target: CompilationTarget) -> Self {
        Self {
            diagnostics: Vec::new(),
            scopes: Vec::new(),
            import_type_query_names: HashMap::new(),
            import_type_query_aliases: HashMap::new(),
            contexts: vec![Context {
                returns_allowed: false,
                return_value_required: false,
                return_type: None,
                return_promise_type: None,
                generator_yield: None,
                await_allowed: true,
                this_allowed: false,
                super_allowed: false,
                break_allowed: false,
                continue_allowed: false,
                catch_depth: 0,
            }],
            class_contexts: Vec::new(),
            classes: HashMap::new(),
            class_definitions: HashSet::new(),
            enums: HashMap::new(),
            interfaces: HashMap::new(),
            transparent_interfaces: HashMap::new(),
            annotation_semantics: AnnotationSemantics::default(),
            qualified_types: HashMap::new(),
            qualified_type_aliases: HashMap::new(),
            qualified_type_exports: HashMap::new(),
            namespace_members: HashMap::new(),
            std_namespaces: HashMap::new(),
            linked_imports: None,
            global_extensions: Vec::new(),
            current_module: None,
            injected_global_interface_spans: HashSet::new(),
            registered_linked_modules: HashSet::new(),
            type_only_import_names: HashSet::new(),
            type_only_namespaces: HashSet::new(),
            readonly_namespace_roots: HashSet::new(),
            namespace_path: Vec::new(),
            types: Vec::new(),
            expression_static_types: HashMap::new(),
            inferred_types: Vec::new(),
            local_type_aliases: Vec::new(),
            type_computations: HashMap::new(),
            type_computation_cache: HashMap::new(),
            type_computation_depth: 0,
            reported_match_value_errors: HashSet::new(),
            reported_match_result_errors: HashSet::new(),
            reported_operator_errors: HashSet::new(),
            reported_indexed_access_errors: HashSet::new(),
            reported_expression_errors: HashSet::new(),
            reported_call_errors: HashSet::new(),
            reported_type_match_instances: HashSet::new(),
            match_value_cache: HashMap::new(),
            arrow_return_overrides: HashMap::new(),
            promise_effects: Vec::new(),
            catch_scopes: Vec::new(),
            next_scope_id: 1,
            unavailable_functions,
            target,
        }
    }

    fn resolve_source_file(&mut self, source_file: &SourceFile) {
        self.annotation_semantics =
            AnnotationSemantics::from_source(source_file, self.linked_imports.as_ref());
        self.push_scope();
        self.install_builtins();
        self.install_global_extensions();
        self.push_scope();

        self.predeclare_scope_bindings(&source_file.statements);
        self.collect_namespace_bindings(&source_file.statements, "");
        for statement in &source_file.statements {
            self.resolve_statement(statement, true);
        }
        self.resolve_export_lists(&source_file.statements);

        self.pop_scope();
        self.pop_scope();
    }

    fn push_scope(&mut self) {
        self.push_scope_with_boundary(false);
    }

    fn push_function_scope(&mut self) {
        self.push_scope_with_boundary(true);
    }

    fn push_scope_with_boundary(&mut self, is_function_boundary: bool) {
        let id = self.next_scope_id;
        self.next_scope_id += 1;
        self.scopes.push(Scope {
            id,
            is_function_boundary,
            values: HashMap::new(),
            types: HashMap::new(),
            type_only_imports: HashSet::new(),
            unresolved_value_types: HashMap::new(),
            type_aliases: HashMap::new(),
            generic_type_parameters: HashMap::new(),
            type_parameters: HashSet::new(),
            function_overloads: HashMap::new(),
            function_contracts: HashMap::new(),
        });
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn install_builtins(&mut self) {
        for name in ["Number", "String", "Boolean", "BigInt", "Symbol", "Object"] {
            let scope = self.scopes.last_mut().expect("scope exists");
            let scope_id = scope.id;
            scope.values.insert(
                name.to_owned(),
                Binding {
                    kind: BindingKind::Builtin,
                    initialized: true,
                    scope_id,
                    type_id: None,
                    constructible: false,
                },
            );
        }

        for (name, required, total) in BUILTIN_TYPES {
            let scope = self.scopes.last_mut().expect("scope exists");
            scope.types.insert(
                (*name).to_owned(),
                TypeBinding {
                    span: Span::new(0, 0),
                    kind: TypeBindingKind::TypeAlias,
                    arity: Some(TypeArity {
                        required: *required,
                        total: *total,
                    }),
                    canonical: Some((*name).to_owned()),
                },
            );
        }
    }

    fn install_global_extensions(&mut self) {
        for extension in self.global_extensions.clone() {
            if self.current_module.as_deref() == Some(extension.module.as_path()) {
                self.injected_global_interface_spans.insert(extension.span);
            }
            let canonical = self.declaration_canonical_name(&extension.interface.name.name);
            let mut interface = extension.interface;
            interface.name.name = canonical.clone();
            if self.lookup_type_binding(&canonical).is_none() {
                let name = Identifier {
                    span: interface.name.span,
                    name: canonical.clone(),
                };
                let arity = Some(type_parameter_arity(&interface.type_parameters));
                if self.declare_type_name(&name, TypeBindingKind::Interface, arity) {
                    self.set_type_binding_canonical(&canonical, Some(canonical.clone()));
                    self.record_generic_type_parameters(&canonical, &interface.type_parameters);
                }
            }
            self.register_interface(&interface);
        }
    }

    fn is_injected_global_interface(&self, statement: &Statement) -> bool {
        matches!(
            &statement.kind,
            StatementKind::Interface(interface)
                if self
                    .injected_global_interface_spans
                    .contains(&interface.span)
        )
    }

    fn predeclare_scope_bindings(&mut self, statements: &[Statement]) {
        for statement in statements {
            self.predeclare_statement_binding(statement);
        }
    }

    fn collect_namespace_bindings(&mut self, statements: &[Statement], parent: &str) {
        for statement in statements {
            let (inner, exported) = match &statement.kind {
                StatementKind::Export(export) => match &export.kind {
                    ExportKind::Declaration(inner) => (inner.as_ref(), true),
                    ExportKind::DefaultDeclaration(inner) => (inner.as_ref(), false),
                    _ => continue,
                },
                _ => (statement, false),
            };

            match &inner.kind {
                StatementKind::Annotation(annotation) if !parent.is_empty() => {
                    self.insert_namespace_member(
                        parent,
                        annotation.name.name.clone(),
                        QualifiedValue {
                            kind: BindingKind::Annotation,
                            exported,
                            constructible: false,
                            span: annotation.name.span,
                            declaration: None,
                            type_id: None,
                        },
                    );
                }
                StatementKind::Namespace(namespace) => {
                    let mut path = parent.to_owned();
                    for (index, segment) in namespace.name.segments.iter().enumerate() {
                        let next_path = join_namespace_path(&path, &segment.name);
                        let member_exported =
                            (index == 0 && path.is_empty()) || index > 0 || exported;
                        if !path.is_empty() {
                            self.insert_namespace_member(
                                &path,
                                segment.name.clone(),
                                QualifiedValue {
                                    kind: BindingKind::Namespace,
                                    exported: member_exported,
                                    constructible: false,
                                    span: segment.span,
                                    declaration: None,
                                    type_id: None,
                                },
                            );
                        }
                        self.qualified_type_exports
                            .insert(next_path.clone(), member_exported);
                        path = next_path;
                    }
                    self.collect_namespace_bindings(&namespace.body, &path);
                }
                StatementKind::Class(class) if !parent.is_empty() => {
                    let canonical = join_namespace_path(parent, &class.name.name);
                    self.register_class(
                        &canonical,
                        class.is_abstract,
                        class.extends.as_ref(),
                        &class.type_parameters,
                        &class.implements,
                        &class.members,
                    );
                    self.qualified_types.insert(
                        canonical.clone(),
                        TypeBinding {
                            span: class.name.span,
                            kind: TypeBindingKind::Class,
                            arity: Some(type_parameter_arity(&class.type_parameters)),
                            canonical: Some(canonical.clone()),
                        },
                    );
                    self.collect_namespace_value(
                        parent,
                        &class.name,
                        BindingKind::Class,
                        exported,
                        true,
                        Some(NamespaceValueDeclaration::Class {
                            canonical: canonical.clone(),
                        }),
                    );
                    self.qualified_type_exports.insert(canonical, exported);
                }
                StatementKind::Function(function) if !parent.is_empty() => {
                    self.collect_namespace_value(
                        parent,
                        &function.name,
                        BindingKind::Function,
                        exported,
                        false,
                        Some(NamespaceValueDeclaration::Function(Box::new(
                            function.clone(),
                        ))),
                    );
                }
                StatementKind::Enum(enum_declaration) if !parent.is_empty() => {
                    let canonical = join_namespace_path(parent, &enum_declaration.name.name);
                    let mut registered = enum_declaration.clone();
                    registered.name.name = canonical.clone();
                    self.register_enum(&registered);
                    self.qualified_types.insert(
                        canonical.clone(),
                        TypeBinding {
                            span: enum_declaration.name.span,
                            kind: TypeBindingKind::Enum,
                            arity: Some(type_parameter_arity(&enum_declaration.type_parameters)),
                            canonical: Some(canonical.clone()),
                        },
                    );
                    self.collect_namespace_value(
                        parent,
                        &enum_declaration.name,
                        BindingKind::Enum,
                        exported,
                        false,
                        Some(NamespaceValueDeclaration::Enum {
                            canonical: canonical.clone(),
                        }),
                    );
                    self.qualified_type_exports.insert(canonical, exported);
                }
                StatementKind::Interface(interface) if !parent.is_empty() => {
                    let canonical = join_namespace_path(parent, &interface.name.name);
                    let mut registered = interface.clone();
                    registered.name.name = canonical.clone();
                    self.register_interface(&registered);
                    self.qualified_types.insert(
                        canonical.clone(),
                        TypeBinding {
                            span: interface.name.span,
                            kind: TypeBindingKind::Interface,
                            arity: Some(type_parameter_arity(&interface.type_parameters)),
                            canonical: Some(canonical.clone()),
                        },
                    );
                    self.qualified_type_exports.insert(canonical, exported);
                }
                StatementKind::TypeAlias(type_alias) if !parent.is_empty() => {
                    let canonical = join_namespace_path(parent, &type_alias.name.name);
                    self.qualified_types.insert(
                        canonical.clone(),
                        TypeBinding {
                            span: type_alias.name.span,
                            kind: TypeBindingKind::TypeAlias,
                            arity: Some(type_parameter_arity(&type_alias.type_parameters)),
                            canonical: Some(canonical.clone()),
                        },
                    );
                    self.qualified_type_aliases
                        .insert(canonical.clone(), type_alias.clone());
                    self.qualified_type_exports.insert(canonical, exported);
                }
                StatementKind::Variable(variable) if !parent.is_empty() => {
                    let kind = match variable.kind {
                        VariableKind::Let => BindingKind::Let,
                        VariableKind::Const => BindingKind::Const,
                    };
                    for declaration in &variable.declarations {
                        for identifier in binding_pattern_identifiers(&declaration.pattern) {
                            self.collect_namespace_value(
                                parent,
                                identifier,
                                kind,
                                exported,
                                false,
                                Some(NamespaceValueDeclaration::Variable {
                                    type_node: declaration.type_node.clone(),
                                    initializer: declaration.initializer.clone(),
                                }),
                            );
                        }
                    }
                }
                StatementKind::Using(using_statement) if !parent.is_empty() => {
                    for declaration in &using_statement.declarations {
                        self.collect_namespace_value(
                            parent,
                            &declaration.name,
                            BindingKind::Const,
                            exported,
                            false,
                            Some(NamespaceValueDeclaration::Variable {
                                type_node: declaration.type_node.clone(),
                                initializer: Some(declaration.initializer.clone()),
                            }),
                        );
                    }
                }
                _ => {}
            }
        }
    }

    fn collect_namespace_value(
        &mut self,
        namespace: &str,
        name: &Identifier,
        kind: BindingKind,
        exported: bool,
        constructible: bool,
        declaration: Option<NamespaceValueDeclaration>,
    ) {
        self.insert_namespace_member(
            namespace,
            name.name.clone(),
            QualifiedValue {
                kind,
                exported,
                constructible,
                span: name.span,
                declaration,
                type_id: None,
            },
        );
    }

    fn insert_namespace_member(&mut self, namespace: &str, name: String, value: QualifiedValue) {
        let existing = self
            .namespace_members
            .get(namespace)
            .and_then(|members| members.get(&name))
            .cloned();
        if let Some(existing) = existing {
            if namespace_value_kinds_conflict(existing.kind, value.kind) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    value.span,
                    "namespace-member-conflict",
                    format!(
                        "namespace member `{namespace}.{name}` conflicts with its earlier definition as `{}` and cannot also be declared as `{}`",
                        binding_kind_label(existing.kind),
                        binding_kind_label(value.kind)
                    ),
                ));
            }
            return;
        }
        self.namespace_members
            .entry(namespace.to_owned())
            .or_default()
            .insert(name, value);
    }

    fn predeclare_statement_binding(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Import(import) => self.predeclare_import(import),
            StatementKind::Function(function) => self.declare_function(function),
            StatementKind::Namespace(namespace) => {
                self.record_namespace_path(&namespace.name.segments);
                if let Some(segment) = namespace.name.segments.first() {
                    self.declare_type_name(segment, TypeBindingKind::Namespace, None);
                    let mergeable = self.current_scope_contains(&segment.name)
                        && self
                            .scopes
                            .last()
                            .and_then(|scope| scope.values.get(&segment.name))
                            .is_some_and(|binding| {
                                value_declarations_merge(binding.kind, BindingKind::Namespace)
                            });
                    if !mergeable || self.lookup(&segment.name).is_none() {
                        self.declare(segment, BindingKind::Namespace, true);
                    }
                }
            }
            StatementKind::Class(class) if !class.name.name.is_empty() => {
                let canonical = self.declaration_canonical_name(&class.name.name);
                self.register_class(
                    &canonical,
                    class.is_abstract,
                    class.extends.as_ref(),
                    &class.type_parameters,
                    &class.implements,
                    &class.members,
                );
                self.declare(&class.name, BindingKind::Class, false);
                self.mark_binding_constructible(&class.name.name);
                self.declare_type_name(
                    &class.name,
                    TypeBindingKind::Class,
                    Some(type_parameter_arity(&class.type_parameters)),
                );
                self.set_type_binding_canonical(&class.name.name, Some(canonical.clone()));
                self.record_qualified_type(
                    &class.name,
                    TypeBindingKind::Class,
                    Some(type_parameter_arity(&class.type_parameters)),
                );
                self.record_generic_type_parameters(&class.name.name, &class.type_parameters);
            }
            StatementKind::Interface(interface) => {
                let canonical = self.declaration_canonical_name(&interface.name.name);
                let mut registered = interface.clone();
                registered.name.name = canonical.clone();
                self.register_interface(&registered);
                self.declare_type_name(
                    &interface.name,
                    TypeBindingKind::Interface,
                    Some(type_parameter_arity(&interface.type_parameters)),
                );
                self.set_type_binding_canonical(&interface.name.name, Some(canonical.clone()));
                self.record_qualified_type(
                    &interface.name,
                    TypeBindingKind::Interface,
                    Some(type_parameter_arity(&interface.type_parameters)),
                );
                self.record_generic_type_parameters(
                    &interface.name.name,
                    &interface.type_parameters,
                );
            }
            StatementKind::Enum(enum_declaration) => {
                let canonical = self.declaration_canonical_name(&enum_declaration.name.name);
                let mut registered = enum_declaration.clone();
                registered.name.name = canonical.clone();
                self.register_enum(&registered);
                self.declare(&enum_declaration.name, BindingKind::Enum, false);
                self.declare_type_name(
                    &enum_declaration.name,
                    TypeBindingKind::Enum,
                    Some(type_parameter_arity(&enum_declaration.type_parameters)),
                );
                self.set_type_binding_canonical(
                    &enum_declaration.name.name,
                    Some(canonical.clone()),
                );
                self.record_qualified_type(
                    &enum_declaration.name,
                    TypeBindingKind::Enum,
                    Some(type_parameter_arity(&enum_declaration.type_parameters)),
                );
                self.record_generic_type_parameters(
                    &enum_declaration.name.name,
                    &enum_declaration.type_parameters,
                );
            }
            StatementKind::TypeAlias(type_alias) => {
                let canonical = self.declaration_canonical_name(&type_alias.name.name);
                let declared = self.declare_type_name(
                    &type_alias.name,
                    TypeBindingKind::TypeAlias,
                    Some(type_parameter_arity(&type_alias.type_parameters)),
                );
                if declared && matches!(type_alias.type_node.kind, TypeNodeKind::TypeQuery(_)) {
                    self.import_type_query_aliases
                        .insert(type_alias.name.name.clone(), type_alias.clone());
                }
                self.set_type_binding_canonical(&type_alias.name.name, Some(canonical.clone()));
                self.record_qualified_type(
                    &type_alias.name,
                    TypeBindingKind::TypeAlias,
                    Some(type_parameter_arity(&type_alias.type_parameters)),
                );
                if !self.namespace_path.is_empty() {
                    self.qualified_type_aliases
                        .insert(canonical, type_alias.clone());
                }
                if declared {
                    self.record_type_alias(type_alias);
                    self.record_generic_type_parameters(
                        &type_alias.name.name,
                        &type_alias.type_parameters,
                    );
                }
            }
            StatementKind::Variable(variable) => self.predeclare_variable(variable),
            StatementKind::Using(using_statement) => {
                for declaration in &using_statement.declarations {
                    self.declare(&declaration.name, BindingKind::Const, false);
                }
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.predeclare_statement_binding(inner);
                }
                _ => {}
            },
            StatementKind::Annotation(annotation) => {
                self.declare_type_name(
                    &annotation.name,
                    TypeBindingKind::Annotation,
                    Some(TypeArity {
                        required: 0,
                        total: 0,
                    }),
                );
            }
            _ => {}
        }
    }

    fn predeclare_import(&mut self, import: &ImportDeclaration) {
        let scope = self.scopes.last_mut().expect("scope exists");
        if import.is_type_only {
            scope.type_only_imports.extend(
                import_type_bindings(import)
                    .into_iter()
                    .map(|local| local.name.clone()),
            );
        } else {
            scope.type_only_imports.extend(
                import
                    .named_imports
                    .iter()
                    .filter(|specifier| specifier.is_type_only)
                    .filter_map(|specifier| {
                        specifier
                            .local
                            .as_ref()
                            .or_else(|| specifier.imported.as_identifier())
                    })
                    .map(|local| local.name.clone()),
            );
        }
        if let Some(exports) = stdlib::module_exports(&import.source.value) {
            if let Some(default_import) = &import.default_import {
                self.diagnostics.push(Diagnostic::error_with_code(
                    default_import.span,
                    "unknown-std-export",
                    format!(
                        "standard module `{}` has no default export",
                        import.source.value
                    ),
                ));
            }

            if let Some(namespace_import) = &import.namespace_import {
                self.declare_type_name(namespace_import, TypeBindingKind::Namespace, None);
                if !import.is_type_only {
                    self.declare(namespace_import, BindingKind::Namespace, true);
                }
                self.std_namespaces.insert(
                    namespace_import.name.clone(),
                    StdNamespaceImport {
                        specifier: import.source.value.clone(),
                        exports,
                        has_value: !import.is_type_only,
                    },
                );
                for export in exports {
                    if let Some(members) = export.enum_members {
                        self.enums.insert(
                            format!("{}.{}", namespace_import.name, export.name),
                            EnumInfo::from_std(export.name, members, export.type_parameter_names),
                        );
                    }
                }
            }

            for specifier in &import.named_imports {
                let imported = module_export_name(&specifier.imported);
                let local = specifier
                    .local
                    .as_ref()
                    .or_else(|| specifier.imported.as_identifier());
                let Some(export) = exports.iter().find(|export| export.name == imported) else {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        local.map_or(specifier.span, |local| local.span),
                        "unknown-std-export",
                        format!(
                            "standard module `{}` does not export `{imported}`",
                            import.source.value
                        ),
                    ));
                    continue;
                };

                let Some(local) = local else {
                    continue;
                };
                let is_type_import = import.is_type_only || specifier.is_type_only;
                if is_type_import && export.kind == stdlib::StdExportKind::Value {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        local.span,
                        "std-value-only-type-import",
                        format!(
                            "`{imported}` is a value-only export of `{}` and cannot be imported with `type`",
                            import.source.value
                        ),
                    ));
                    continue;
                }
                if !is_type_import && export.kind == stdlib::StdExportKind::Type {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        local.span,
                        "std-type-only-import",
                        format!(
                            "`{imported}` is a type-only export of `{}`; use `import type`",
                            import.source.value
                        ),
                    ));
                    continue;
                }

                let has_type = export.kind != stdlib::StdExportKind::Value;
                if has_type {
                    let arity = export
                        .type_arguments
                        .map(|(required, total)| TypeArity { required, total });
                    let kind = if self.annotation_semantics.is_annotation_name(export.name) {
                        TypeBindingKind::Annotation
                    } else {
                        TypeBindingKind::Import
                    };
                    if self.declare_type_name(local, kind, arity) {
                        self.set_type_binding_canonical(&local.name, Some(export.name.to_owned()));
                    }
                    if let Some(members) = export.enum_members {
                        let info =
                            EnumInfo::from_std(export.name, members, export.type_parameter_names);
                        self.enums.insert(local.name.clone(), info.clone());
                        self.enums.entry(export.name.to_owned()).or_insert(info);
                    }
                }
                if !is_type_import {
                    let value_kind = if self.annotation_semantics.is_annotation_name(export.name) {
                        BindingKind::Annotation
                    } else {
                        BindingKind::Import
                    };
                    self.declare(local, value_kind, true);
                    if export.constructible {
                        self.mark_binding_constructible(&local.name);
                    }
                }
            }
            return;
        }

        if stdlib::is_std_specifier(&import.source.value) {
            self.diagnostics.push(Diagnostic::error_with_code(
                import.source.span,
                "unknown-std-module",
                format!("unknown standard module `{}`", import.source.value),
            ));
            return;
        }

        if self.linked_imports.is_some() {
            self.predeclare_linked_import(import);
            return;
        }

        for local in import_bindings(import) {
            self.declare(local, BindingKind::Import, false);
        }
        for local in import_type_bindings(import) {
            self.declare_type_name(local, TypeBindingKind::Import, None);
        }
        for local in import_bindings(import) {
            self.mark_binding_constructible(&local.name);
        }
    }

    fn initialize_import(&mut self, import: &ImportDeclaration) {
        if stdlib::is_std_specifier(&import.source.value) {
            return;
        }
        for local in import_bindings(import) {
            if self.current_scope_contains(&local.name) {
                self.initialize_binding_if_kind(local, BindingKind::Import);
            } else {
                self.declare(local, BindingKind::Import, true);
            }
        }
    }

    fn predeclare_linked_import(&mut self, import: &ImportDeclaration) {
        let Some(environment) = self.linked_imports.clone() else {
            return;
        };

        if let Some(default) = &import.default_import {
            if let Some(binding) = environment.named.get(&default.name).cloned() {
                self.predeclare_linked_named_import(default, binding);
            } else {
                self.declare_missing_linked_import(default, import.is_type_only);
            }
        }

        for specifier in &import.named_imports {
            let local = specifier
                .local
                .as_ref()
                .or_else(|| specifier.imported.as_identifier());
            let Some(local) = local else {
                continue;
            };
            if let Some(binding) = environment.named.get(&local.name).cloned() {
                self.predeclare_linked_named_import(local, binding);
            } else {
                let type_only = import.is_type_only || specifier.is_type_only;
                self.declare_missing_linked_import(local, type_only);
            }
        }

        if let Some(namespace) = &import.namespace_import {
            if let Some(binding) = environment.namespaces.get(&namespace.name).cloned() {
                self.predeclare_linked_namespace_import(namespace, binding);
            } else {
                self.declare_type_name(namespace, TypeBindingKind::Import, None);
            }
        }
    }

    fn declare_missing_linked_import(&mut self, local: &Identifier, type_only: bool) {
        if type_only {
            self.declare_type_name(local, TypeBindingKind::Import, None);
            self.type_only_import_names.insert(local.name.clone());
            return;
        }
        self.declare(local, BindingKind::Import, true);
        self.declare_type_name(local, TypeBindingKind::Import, None);
        self.mark_binding_constructible(&local.name);
    }

    fn predeclare_linked_namespace_import(
        &mut self,
        local: &Identifier,
        import: LinkedNamespaceImport,
    ) {
        self.import_type_query_names.insert(
            import.module.path.to_string_lossy().into_owned(),
            local.name.clone(),
        );
        self.register_linked_module_types(&import.module);
        self.declare_type_name(local, TypeBindingKind::Namespace, None);
        if import.type_only {
            self.type_only_import_names.insert(local.name.clone());
            self.type_only_namespaces.insert(local.name.clone());
        } else {
            self.declare(local, BindingKind::Namespace, true);
            self.readonly_namespace_roots.insert(local.name.clone());
        }
        let namespace = LinkedNamespace {
            members: import.module.exports.clone(),
        };
        self.materialize_linked_namespace(
            &local.name,
            &namespace,
            &import.module,
            !import.type_only,
        );
    }

    fn predeclare_linked_named_import(&mut self, local: &Identifier, import: LinkedImport) {
        self.register_linked_module_types(&import.module);
        if let Some(ty) = import.export.ty.clone() {
            self.declare_linked_type_binding(local, &ty, &import.module);
        }
        if import.type_only {
            self.type_only_import_names.insert(local.name.clone());
            if let Some(namespace) = import.export.namespace.clone() {
                self.materialize_linked_namespace(&local.name, &namespace, &import.module, false);
            }
            return;
        }

        match import.export.value.clone() {
            Some(LinkedValue::Function(function)) => {
                let mut function = self.rewrite_linked_function(&function, &import.module);
                function.name = local.clone();
                self.declare_function(&function);
            }
            Some(LinkedValue::Class { canonical, .. }) => {
                self.declare(local, BindingKind::Import, true);
                self.mark_binding_constructible(&local.name);
                let constructor = self.constructor_static_type(&canonical);
                self.set_binding_type(&local.name, Some(constructor));
            }
            Some(LinkedValue::Enum { canonical, .. }) => {
                self.declare(local, BindingKind::Import, true);
                let enum_type = self.intern_type(StaticType::Enum(canonical));
                self.set_binding_type(&local.name, Some(enum_type));
            }
            Some(LinkedValue::Annotation(_)) => {
                self.declare(local, BindingKind::Annotation, true);
                self.declare_type_name(local, TypeBindingKind::Annotation, None);
            }
            Some(LinkedValue::Macro(_)) => {
                self.declare(local, BindingKind::Function, true);
            }
            Some(LinkedValue::Variable {
                kind,
                type_node,
                initializer,
            }) => {
                self.declare(local, BindingKind::Import, true);
                let type_id = self.linked_value_static_type(
                    &LinkedValue::Variable {
                        kind,
                        type_node,
                        initializer,
                    },
                    &import.module,
                );
                self.set_binding_type(&local.name, type_id);
            }
            Some(LinkedValue::Namespace) => {
                self.declare(local, BindingKind::Namespace, true);
                self.readonly_namespace_roots.insert(local.name.clone());
            }
            Some(LinkedValue::Expression(expression)) => {
                self.declare(local, BindingKind::Import, true);
                let type_id = self
                    .rewrite_linked_expression(&expression)
                    .and_then(|expression| self.static_type_for_expression(&expression));
                self.set_binding_type(&local.name, type_id);
            }
            None => {}
        }

        if let Some(namespace) = import.export.namespace {
            self.materialize_linked_namespace(&local.name, &namespace, &import.module, true);
        }
    }

    fn declare_linked_type_binding(
        &mut self,
        local: &Identifier,
        ty: &LinkedType,
        module: &LinkedModule,
    ) {
        let kind = match ty {
            LinkedType::Class { .. } => TypeBindingKind::Class,
            LinkedType::Interface { .. } => TypeBindingKind::Interface,
            LinkedType::Enum { .. } => TypeBindingKind::Enum,
            LinkedType::TypeAlias { .. } => TypeBindingKind::TypeAlias,
            LinkedType::Namespace(_) => TypeBindingKind::Namespace,
        };
        let arity = ty
            .arity()
            .map(|(required, total)| TypeArity { required, total });
        self.register_linked_type(ty, module);
        if !self.declare_type_name(local, kind, arity) {
            return;
        }
        self.set_type_binding_canonical(&local.name, ty.canonical().map(str::to_owned));
        if let LinkedType::TypeAlias { declaration, .. } = ty {
            let mut alias = self.rewrite_linked_type_alias(declaration, module);
            alias.name = local.clone();
            self.record_type_alias(&alias);
            self.record_generic_type_parameters(&local.name, &alias.type_parameters);
        }
    }

    fn register_linked_module_types(&mut self, module: &LinkedModule) {
        if !self.registered_linked_modules.insert(module.path.clone()) {
            return;
        }
        let prefix = self
            .import_type_query_names
            .get(&*module.path.to_string_lossy())
            .cloned();
        if let Some(prefix) = prefix {
            let namespace = LinkedNamespace {
                members: module.exports.clone(),
            };
            self.register_linked_module_type_query_members(&prefix, &namespace, module);
        }
        for export in module.exports.values() {
            self.register_linked_export_types(export, module);
            if let Some(namespace) = &export.namespace {
                self.register_linked_namespace_types(namespace, module);
            }
        }
    }

    fn register_linked_namespace_types(
        &mut self,
        namespace: &LinkedNamespace,
        module: &LinkedModule,
    ) {
        let prefix = self
            .import_type_query_names
            .get(&*module.path.to_string_lossy())
            .cloned();
        if let Some(prefix) = prefix {
            self.register_linked_module_type_query_members(&prefix, namespace, module);
        }
        for export in namespace.members.values() {
            self.register_linked_export_types(export, module);
            if let Some(nested) = &export.namespace {
                self.register_linked_namespace_types(nested, module);
            }
        }
    }

    fn register_linked_export_types(&mut self, export: &LinkedExport, module: &LinkedModule) {
        let Some(ty) = &export.ty else {
            return;
        };
        if !matches!(ty, LinkedType::Namespace(_)) {
            self.register_linked_type(ty, module);
        }
    }

    fn register_linked_module_type_query_members(
        &mut self,
        prefix: &str,
        namespace: &LinkedNamespace,
        module: &LinkedModule,
    ) {
        for (name, export) in &namespace.members {
            let path = join_namespace_path(prefix, name);
            if let Some(ty) = &export.ty {
                self.register_linked_type(ty, module);
                self.qualified_types.insert(
                    path.clone(),
                    TypeBinding {
                        span: export_span(export),
                        kind: match ty {
                            LinkedType::Class { .. } => TypeBindingKind::Class,
                            LinkedType::Interface { .. } => TypeBindingKind::Interface,
                            LinkedType::Enum { .. } => TypeBindingKind::Enum,
                            LinkedType::TypeAlias { .. } => TypeBindingKind::TypeAlias,
                            LinkedType::Namespace(_) => TypeBindingKind::Namespace,
                        },
                        arity: linked_type_arity(ty),
                        canonical: ty.canonical().map(str::to_owned),
                    },
                );
            }
            if let Some(nested) = &export.namespace {
                self.register_linked_module_type_query_members(&path, nested, module);
            }
        }
    }

    fn register_linked_type(&mut self, ty: &LinkedType, module: &LinkedModule) {
        match ty {
            LinkedType::Class {
                declaration,
                canonical,
            } => {
                if self.classes.contains_key(canonical) {
                    return;
                }
                let mut declaration = self.rewrite_linked_class(declaration, module);
                declaration.name.name = canonical.clone();
                self.register_class(
                    canonical,
                    declaration.is_abstract,
                    declaration.extends.as_ref(),
                    &declaration.type_parameters,
                    &declaration.implements,
                    &declaration.members,
                );
                self.qualified_types.insert(
                    canonical.clone(),
                    TypeBinding {
                        span: declaration.name.span,
                        kind: TypeBindingKind::Class,
                        arity: Some(type_parameter_arity(&declaration.type_parameters)),
                        canonical: Some(canonical.clone()),
                    },
                );
            }
            LinkedType::Interface {
                declaration,
                canonical,
            } => {
                if self.interfaces.contains_key(canonical) {
                    return;
                }
                let mut declaration = self.rewrite_linked_interface(declaration, module);
                declaration.name.name = canonical.clone();
                self.register_interface(&declaration);
                self.qualified_types.insert(
                    canonical.clone(),
                    TypeBinding {
                        span: declaration.name.span,
                        kind: TypeBindingKind::Interface,
                        arity: Some(type_parameter_arity(&declaration.type_parameters)),
                        canonical: Some(canonical.clone()),
                    },
                );
            }
            LinkedType::Enum {
                declaration,
                canonical,
            } => {
                if self.enums.contains_key(canonical) {
                    return;
                }
                let mut declaration = self.rewrite_linked_enum(declaration, module);
                declaration.name.name = canonical.clone();
                self.register_enum(&declaration);
                self.qualified_types.insert(
                    canonical.clone(),
                    TypeBinding {
                        span: declaration.name.span,
                        kind: TypeBindingKind::Enum,
                        arity: Some(type_parameter_arity(&declaration.type_parameters)),
                        canonical: Some(canonical.clone()),
                    },
                );
            }
            LinkedType::TypeAlias {
                declaration,
                canonical,
            } => {
                let mut declaration = self.rewrite_linked_type_alias(declaration, module);
                declaration.name.name = canonical.clone();
                self.qualified_type_aliases
                    .entry(canonical.clone())
                    .or_insert(declaration.clone());
                self.qualified_types
                    .entry(canonical.clone())
                    .or_insert(TypeBinding {
                        span: declaration.name.span,
                        kind: TypeBindingKind::TypeAlias,
                        arity: Some(type_parameter_arity(&declaration.type_parameters)),
                        canonical: Some(canonical.clone()),
                    });
            }
            LinkedType::Namespace(_) => {}
        }
    }

    fn materialize_linked_namespace(
        &mut self,
        prefix: &str,
        namespace: &LinkedNamespace,
        module: &LinkedModule,
        values: bool,
    ) {
        for (name, export) in &namespace.members {
            let path = join_namespace_path(prefix, name);
            if let Some(ty) = &export.ty {
                match ty {
                    LinkedType::Class { .. } => {
                        self.register_linked_type(ty, module);
                        self.qualified_types.insert(
                            path.clone(),
                            TypeBinding {
                                span: export_span(export),
                                kind: TypeBindingKind::Class,
                                arity: linked_type_arity(ty),
                                canonical: ty.canonical().map(str::to_owned),
                            },
                        );
                    }
                    LinkedType::Interface { .. } => {
                        self.register_linked_type(ty, module);
                        self.qualified_types.insert(
                            path.clone(),
                            TypeBinding {
                                span: export_span(export),
                                kind: TypeBindingKind::Interface,
                                arity: linked_type_arity(ty),
                                canonical: ty.canonical().map(str::to_owned),
                            },
                        );
                    }
                    LinkedType::Enum { .. } => {
                        self.register_linked_type(ty, module);
                        self.qualified_types.insert(
                            path.clone(),
                            TypeBinding {
                                span: export_span(export),
                                kind: TypeBindingKind::Enum,
                                arity: linked_type_arity(ty),
                                canonical: ty.canonical().map(str::to_owned),
                            },
                        );
                    }
                    LinkedType::TypeAlias { .. } => {
                        self.register_linked_type(ty, module);
                        self.qualified_types.insert(
                            path.clone(),
                            TypeBinding {
                                span: export_span(export),
                                kind: TypeBindingKind::TypeAlias,
                                arity: linked_type_arity(ty),
                                canonical: ty.canonical().map(str::to_owned),
                            },
                        );
                    }
                    LinkedType::Namespace(_) => {
                        self.qualified_types
                            .entry(path.clone())
                            .or_insert(TypeBinding {
                                span: export_span(export),
                                kind: TypeBindingKind::Namespace,
                                arity: None,
                                canonical: None,
                            });
                    }
                }
            }

            if values {
                if let Some(value) = &export.value {
                    let qualified = match value {
                        LinkedValue::Function(function) => QualifiedValue {
                            kind: BindingKind::Function,
                            exported: true,
                            constructible: false,
                            span: function.name.span,
                            declaration: Some(NamespaceValueDeclaration::Function(Box::new(
                                self.rewrite_linked_function(function, module),
                            ))),
                            type_id: None,
                        },
                        LinkedValue::Class { canonical, .. } => QualifiedValue {
                            kind: BindingKind::Class,
                            exported: true,
                            constructible: true,
                            span: export_span(export),
                            declaration: Some(NamespaceValueDeclaration::Class {
                                canonical: canonical.clone(),
                            }),
                            type_id: None,
                        },
                        LinkedValue::Enum { canonical, .. } => QualifiedValue {
                            kind: BindingKind::Enum,
                            exported: true,
                            constructible: false,
                            span: export_span(export),
                            declaration: Some(NamespaceValueDeclaration::Enum {
                                canonical: canonical.clone(),
                            }),
                            type_id: None,
                        },
                        LinkedValue::Annotation(_) => QualifiedValue {
                            kind: BindingKind::Annotation,
                            exported: true,
                            constructible: false,
                            span: export_span(export),
                            declaration: None,
                            type_id: None,
                        },
                        LinkedValue::Macro(_) => QualifiedValue {
                            kind: BindingKind::Function,
                            exported: true,
                            constructible: false,
                            span: export_span(export),
                            declaration: None,
                            type_id: None,
                        },
                        LinkedValue::Variable {
                            kind,
                            type_node,
                            initializer,
                        } => QualifiedValue {
                            kind: match kind {
                                VariableKind::Let => BindingKind::Let,
                                VariableKind::Const => BindingKind::Const,
                            },
                            exported: true,
                            constructible: false,
                            span: export_span(export),
                            declaration: Some(NamespaceValueDeclaration::Variable {
                                type_node: type_node
                                    .as_ref()
                                    .map(|node| self.rewrite_linked_type_node(node, module)),
                                initializer: initializer.clone(),
                            }),
                            type_id: None,
                        },
                        LinkedValue::Namespace => QualifiedValue {
                            kind: BindingKind::Namespace,
                            exported: true,
                            constructible: false,
                            span: export_span(export),
                            declaration: None,
                            type_id: None,
                        },
                        LinkedValue::Expression(expression) => QualifiedValue {
                            kind: BindingKind::Const,
                            exported: true,
                            constructible: false,
                            span: export_span(export),
                            declaration: Some(NamespaceValueDeclaration::Expression(
                                expression.clone(),
                            )),
                            type_id: None,
                        },
                    };
                    self.insert_namespace_member(prefix, name.clone(), qualified);
                }
            }

            if let Some(nested) = &export.namespace {
                self.materialize_linked_namespace(&path, nested, module, values);
            }
        }
    }

    fn linked_value_static_type(
        &mut self,
        value: &LinkedValue,
        module: &LinkedModule,
    ) -> Option<usize> {
        match value {
            LinkedValue::Variable {
                type_node,
                initializer,
                ..
            } => {
                if let Some(type_node) = type_node {
                    let rewritten = self.rewrite_linked_type_node(type_node, module);
                    self.static_type_for_annotation(&rewritten)
                } else {
                    let initializer = initializer
                        .as_ref()
                        .and_then(|expression| self.rewrite_linked_expression(expression))?;
                    self.static_type_for_expression(&initializer)
                }
            }
            LinkedValue::Class { canonical, .. } => Some(self.constructor_static_type(canonical)),
            LinkedValue::Enum { canonical, .. } => {
                Some(self.intern_type(StaticType::Enum(canonical.clone())))
            }
            LinkedValue::Annotation(_) | LinkedValue::Macro(_) => None,
            LinkedValue::Function(function) => {
                let function = self.rewrite_linked_function(function, module);
                self.callable_static_type(
                    &function.type_parameters,
                    &function.parameters,
                    function.return_type.as_ref(),
                    function.is_async,
                )
            }
            LinkedValue::Expression(expression) => {
                let expression = self.rewrite_linked_expression(expression)?;
                self.static_type_for_expression(&expression)
            }
            LinkedValue::Namespace => Some(self.intern_type(StaticType::Object)),
        }
    }

    fn rewrite_linked_type_node(&self, type_node: &TypeNode, module: &LinkedModule) -> TypeNode {
        self.rewrite_linked_type_node_with_parameters(type_node, module, &HashSet::new())
    }

    fn rewrite_linked_type_node_with_parameters(
        &self,
        type_node: &TypeNode,
        module: &LinkedModule,
        type_parameters: &HashSet<String>,
    ) -> TypeNode {
        let kind = match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                let arguments = arguments
                    .iter()
                    .map(|argument| {
                        self.rewrite_linked_type_node_with_parameters(
                            argument,
                            module,
                            type_parameters,
                        )
                    })
                    .collect::<Vec<_>>();
                if !type_parameters.contains(&name.name) {
                    if let Some(ty) = module.type_reference(std::slice::from_ref(&name.name)) {
                        if let Some(canonical) = ty.canonical() {
                            return TypeNode {
                                span: type_node.span,
                                kind: TypeNodeKind::Named {
                                    name: Identifier {
                                        span: name.span,
                                        name: canonical.to_owned(),
                                    },
                                    arguments,
                                },
                            };
                        }
                    }
                }
                TypeNodeKind::Named {
                    name: name.clone(),
                    arguments,
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let arguments = arguments
                    .iter()
                    .map(|argument| {
                        self.rewrite_linked_type_node_with_parameters(
                            argument,
                            module,
                            type_parameters,
                        )
                    })
                    .collect::<Vec<_>>();
                let segments = name
                    .segments
                    .iter()
                    .map(|segment| segment.name.clone())
                    .collect::<Vec<_>>();
                if !segments
                    .first()
                    .is_some_and(|segment| type_parameters.contains(segment))
                {
                    if let Some(ty) = module.type_reference(&segments) {
                        if let Some(canonical) = ty.canonical() {
                            return TypeNode {
                                span: type_node.span,
                                kind: TypeNodeKind::Named {
                                    name: Identifier {
                                        span: name.span,
                                        name: canonical.to_owned(),
                                    },
                                    arguments,
                                },
                            };
                        }
                    }
                }
                TypeNodeKind::Qualified {
                    name: name.clone(),
                    arguments,
                }
            }
            TypeNodeKind::Array(inner) => TypeNodeKind::Array(Box::new(
                self.rewrite_linked_type_node_with_parameters(inner, module, type_parameters),
            )),
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => TypeNodeKind::IndexedAccess {
                object_type: Box::new(self.rewrite_linked_type_node_with_parameters(
                    object_type,
                    module,
                    type_parameters,
                )),
                index_type: Box::new(self.rewrite_linked_type_node_with_parameters(
                    index_type,
                    module,
                    type_parameters,
                )),
            },
            TypeNodeKind::Readonly(inner) => TypeNodeKind::Readonly(Box::new(
                self.rewrite_linked_type_node_with_parameters(inner, module, type_parameters),
            )),
            TypeNodeKind::Tuple(items) => TypeNodeKind::Tuple(
                items
                    .iter()
                    .map(|item| {
                        self.rewrite_linked_type_node_with_parameters(item, module, type_parameters)
                    })
                    .collect(),
            ),
            TypeNodeKind::Optional(inner) => TypeNodeKind::Optional(Box::new(
                self.rewrite_linked_type_node_with_parameters(inner, module, type_parameters),
            )),
            TypeNodeKind::Rest(inner) => TypeNodeKind::Rest(Box::new(
                self.rewrite_linked_type_node_with_parameters(inner, module, type_parameters),
            )),
            TypeNodeKind::NamedTupleElement {
                name,
                optional,
                type_node,
            } => TypeNodeKind::NamedTupleElement {
                name: name.clone(),
                optional: *optional,
                type_node: Box::new(self.rewrite_linked_type_node_with_parameters(
                    type_node,
                    module,
                    type_parameters,
                )),
            },
            TypeNodeKind::Parenthesized(inner) => TypeNodeKind::Parenthesized(Box::new(
                self.rewrite_linked_type_node_with_parameters(inner, module, type_parameters),
            )),
            TypeNodeKind::Infer { name, constraint } => TypeNodeKind::Infer {
                name: name.clone(),
                constraint: constraint.as_ref().map(|constraint| {
                    Box::new(self.rewrite_linked_type_node_with_parameters(
                        constraint,
                        module,
                        type_parameters,
                    ))
                }),
            },
            TypeNodeKind::Function(function) => {
                let mut parameters = type_parameters.clone();
                parameters.extend(
                    function
                        .type_parameters
                        .iter()
                        .map(|parameter| parameter.name.name.clone()),
                );
                TypeNodeKind::Function(TypeFunction {
                    type_parameters: function
                        .type_parameters
                        .iter()
                        .map(|parameter| {
                            self.rewrite_linked_type_parameter(parameter, module, &parameters)
                        })
                        .collect(),
                    parameters: function
                        .parameters
                        .iter()
                        .map(|parameter| TypeFunctionParameter {
                            span: parameter.span,
                            name: parameter.name.clone(),
                            type_node: self.rewrite_linked_type_node_with_parameters(
                                &parameter.type_node,
                                module,
                                &parameters,
                            ),
                            optional: parameter.optional,
                            is_rest: parameter.is_rest,
                        })
                        .collect(),
                    type_node: Box::new(self.rewrite_linked_type_node_with_parameters(
                        &function.type_node,
                        module,
                        &parameters,
                    )),
                    is_construct: function.is_construct,
                })
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => TypeNodeKind::Conditional {
                check_type: Box::new(self.rewrite_linked_type_node_with_parameters(
                    check_type,
                    module,
                    type_parameters,
                )),
                extends_type: Box::new(self.rewrite_linked_type_node_with_parameters(
                    extends_type,
                    module,
                    type_parameters,
                )),
                true_type: Box::new(self.rewrite_linked_type_node_with_parameters(
                    true_type,
                    module,
                    type_parameters,
                )),
                false_type: Box::new(self.rewrite_linked_type_node_with_parameters(
                    false_type,
                    module,
                    type_parameters,
                )),
            },
            TypeNodeKind::Comparison {
                left,
                operator,
                right,
            } => TypeNodeKind::Comparison {
                left: Box::new(self.rewrite_linked_type_node_with_parameters(
                    left,
                    module,
                    type_parameters,
                )),
                operator: *operator,
                right: Box::new(self.rewrite_linked_type_node_with_parameters(
                    right,
                    module,
                    type_parameters,
                )),
            },
            TypeNodeKind::Wildcard
            | TypeNodeKind::Literal(_)
            | TypeNodeKind::TypeQuery(_)
            | TypeNodeKind::Object(_)
            | TypeNodeKind::Mapped(_)
            | TypeNodeKind::TemplateLiteral(_)
            | TypeNodeKind::Match(_) => type_node.kind.clone(),
        };
        TypeNode {
            span: type_node.span,
            kind,
        }
    }

    fn rewrite_linked_type_parameter(
        &self,
        parameter: &TypeParameter,
        module: &LinkedModule,
        type_parameters: &HashSet<String>,
    ) -> TypeParameter {
        TypeParameter {
            span: parameter.span,
            name: parameter.name.clone(),
            constraint: parameter.constraint.as_ref().map(|constraint| {
                self.rewrite_linked_type_node_with_parameters(constraint, module, type_parameters)
            }),
            default: parameter.default.as_ref().map(|default| {
                self.rewrite_linked_type_node_with_parameters(default, module, type_parameters)
            }),
        }
    }

    fn rewrite_linked_parameters(
        &self,
        parameters: &[Parameter],
        module: &LinkedModule,
        type_parameters: &HashSet<String>,
    ) -> Vec<Parameter> {
        parameters
            .iter()
            .map(|parameter| Parameter {
                span: parameter.span,
                annotations: parameter.annotations.clone(),
                modifiers: parameter.modifiers.clone(),
                pattern: parameter.pattern.clone(),
                optional: parameter.optional,
                is_rest: parameter.is_rest,
                type_node: parameter.type_node.as_ref().map(|type_node| {
                    self.rewrite_linked_type_node_with_parameters(
                        type_node,
                        module,
                        type_parameters,
                    )
                }),
                default_value: parameter.default_value.clone(),
            })
            .collect()
    }

    fn rewrite_linked_function(
        &self,
        function: &FunctionDeclaration,
        module: &LinkedModule,
    ) -> FunctionDeclaration {
        let type_parameters = function
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        FunctionDeclaration {
            span: function.span,
            annotations: function.annotations.clone(),
            name: function.name.clone(),
            type_parameters: function
                .type_parameters
                .iter()
                .map(|parameter| {
                    self.rewrite_linked_type_parameter(parameter, module, &type_parameters)
                })
                .collect(),
            parameters: self.rewrite_linked_parameters(
                &function.parameters,
                module,
                &type_parameters,
            ),
            return_type: function.return_type.as_ref().map(|type_node| {
                self.rewrite_linked_type_node_with_parameters(type_node, module, &type_parameters)
            }),
            body: function.body.clone(),
            is_async: function.is_async,
            is_generator: function.is_generator,
        }
    }

    fn rewrite_linked_class(
        &self,
        class: &ClassDeclaration,
        module: &LinkedModule,
    ) -> ClassDeclaration {
        let type_parameters = class
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        ClassDeclaration {
            span: class.span,
            annotations: class.annotations.clone(),
            name: class.name.clone(),
            is_abstract: class.is_abstract,
            type_parameters: class
                .type_parameters
                .iter()
                .map(|parameter| {
                    self.rewrite_linked_type_parameter(parameter, module, &type_parameters)
                })
                .collect(),
            extends: class.extends.as_ref().map(|extends| match extends {
                ClassHeritage::Type(type_node) => {
                    ClassHeritage::Type(self.rewrite_linked_type_node_with_parameters(
                        type_node,
                        module,
                        &type_parameters,
                    ))
                }
                ClassHeritage::Expression(expression) => {
                    ClassHeritage::Expression(expression.clone())
                }
            }),
            implements: class
                .implements
                .iter()
                .map(|interface| {
                    self.rewrite_linked_type_node_with_parameters(
                        interface,
                        module,
                        &type_parameters,
                    )
                })
                .collect(),
            members: class
                .members
                .iter()
                .map(|member| {
                    let kind = match &member.kind {
                        ClassMemberKind::Field(field) => {
                            ClassMemberKind::Field(ClassFieldDeclaration {
                                span: field.span,
                                modifiers: field.modifiers.clone(),
                                name: field.name.clone(),
                                optional: field.optional,
                                definite: field.definite,
                                type_node: field.type_node.as_ref().map(|type_node| {
                                    self.rewrite_linked_type_node_with_parameters(
                                        type_node,
                                        module,
                                        &type_parameters,
                                    )
                                }),
                                initializer: field.initializer.clone(),
                            })
                        }
                        ClassMemberKind::Method(method) => {
                            let mut parameters = type_parameters.clone();
                            parameters.extend(
                                method
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| parameter.name.name.clone()),
                            );
                            ClassMemberKind::Method(ClassMethodDeclaration {
                                span: method.span,
                                modifiers: method.modifiers.clone(),
                                name: method.name.clone(),
                                type_parameters: method
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| {
                                        self.rewrite_linked_type_parameter(
                                            parameter,
                                            module,
                                            &parameters,
                                        )
                                    })
                                    .collect(),
                                parameters: self.rewrite_linked_parameters(
                                    &method.parameters,
                                    module,
                                    &parameters,
                                ),
                                return_type: method.return_type.as_ref().map(|type_node| {
                                    self.rewrite_linked_type_node_with_parameters(
                                        type_node,
                                        module,
                                        &parameters,
                                    )
                                }),
                                body: method.body.clone(),
                                is_async: method.is_async,
                                is_generator: method.is_generator,
                            })
                        }
                        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                            let rewritten = ClassAccessorDeclaration {
                                span: accessor.span,
                                modifiers: accessor.modifiers.clone(),
                                name: accessor.name.clone(),
                                parameters: self.rewrite_linked_parameters(
                                    &accessor.parameters,
                                    module,
                                    &type_parameters,
                                ),
                                return_type: accessor.return_type.as_ref().map(|type_node| {
                                    self.rewrite_linked_type_node_with_parameters(
                                        type_node,
                                        module,
                                        &type_parameters,
                                    )
                                }),
                                body: accessor.body.clone(),
                                is_async: accessor.is_async,
                            };
                            if matches!(member.kind, ClassMemberKind::Getter(_)) {
                                ClassMemberKind::Getter(rewritten)
                            } else {
                                ClassMemberKind::Setter(rewritten)
                            }
                        }
                        ClassMemberKind::Constructor(constructor) => {
                            let mut parameters = type_parameters.clone();
                            parameters.extend(
                                constructor
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| parameter.name.name.clone()),
                            );
                            ClassMemberKind::Constructor(ClassConstructorDeclaration {
                                span: constructor.span,
                                modifiers: constructor.modifiers.clone(),
                                type_parameters: constructor
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| {
                                        self.rewrite_linked_type_parameter(
                                            parameter,
                                            module,
                                            &parameters,
                                        )
                                    })
                                    .collect(),
                                parameters: self.rewrite_linked_parameters(
                                    &constructor.parameters,
                                    module,
                                    &parameters,
                                ),
                                body: constructor.body.clone(),
                            })
                        }
                        ClassMemberKind::IndexSignature(signature) => {
                            ClassMemberKind::IndexSignature(IndexSignatureDeclaration {
                                span: signature.span,
                                readonly: signature.readonly,
                                parameter_name: signature.parameter_name.clone(),
                                parameter_type: self.rewrite_linked_type_node_with_parameters(
                                    &signature.parameter_type,
                                    module,
                                    &type_parameters,
                                ),
                                type_node: self.rewrite_linked_type_node_with_parameters(
                                    &signature.type_node,
                                    module,
                                    &type_parameters,
                                ),
                            })
                        }
                        ClassMemberKind::StaticBlock(block) => {
                            ClassMemberKind::StaticBlock(block.clone())
                        }
                    };
                    ClassMember {
                        span: member.span,
                        annotations: member.annotations.clone(),
                        kind,
                    }
                })
                .collect(),
        }
    }

    fn rewrite_linked_interface(
        &self,
        interface: &InterfaceDeclaration,
        module: &LinkedModule,
    ) -> InterfaceDeclaration {
        let type_parameters = interface
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        InterfaceDeclaration {
            span: interface.span,
            annotations: interface.annotations.clone(),
            name: interface.name.clone(),
            type_parameters: interface
                .type_parameters
                .iter()
                .map(|parameter| {
                    self.rewrite_linked_type_parameter(parameter, module, &type_parameters)
                })
                .collect(),
            extends: interface
                .extends
                .iter()
                .map(|parent| {
                    self.rewrite_linked_type_node_with_parameters(parent, module, &type_parameters)
                })
                .collect(),
            type_computation: interface.type_computation.clone(),
            members: interface
                .members
                .iter()
                .map(|member| {
                    let kind = match &member.kind {
                        InterfaceMemberKind::Field(field) => {
                            InterfaceMemberKind::Field(InterfaceFieldDeclaration {
                                span: field.span,
                                modifiers: field.modifiers.clone(),
                                name: field.name.clone(),
                                optional: field.optional,
                                type_node: self.rewrite_linked_type_node_with_parameters(
                                    &field.type_node,
                                    module,
                                    &type_parameters,
                                ),
                            })
                        }
                        InterfaceMemberKind::Method(method)
                        | InterfaceMemberKind::Getter(method)
                        | InterfaceMemberKind::Setter(method) => {
                            let mut parameters = type_parameters.clone();
                            parameters.extend(
                                method
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| parameter.name.name.clone()),
                            );
                            let rewritten = InterfaceMethodDeclaration {
                                span: method.span,
                                name: method.name.clone(),
                                optional: method.optional,
                                type_parameters: method
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| {
                                        self.rewrite_linked_type_parameter(
                                            parameter,
                                            module,
                                            &parameters,
                                        )
                                    })
                                    .collect(),
                                parameters: self.rewrite_linked_parameters(
                                    &method.parameters,
                                    module,
                                    &parameters,
                                ),
                                return_type: method.return_type.as_ref().map(|type_node| {
                                    self.rewrite_linked_type_node_with_parameters(
                                        type_node,
                                        module,
                                        &parameters,
                                    )
                                }),
                                body: method.body.clone(),
                                is_async: method.is_async,
                                is_generator: method.is_generator,
                            };
                            match member.kind {
                                InterfaceMemberKind::Getter(_) => {
                                    InterfaceMemberKind::Getter(rewritten)
                                }
                                InterfaceMemberKind::Setter(_) => {
                                    InterfaceMemberKind::Setter(rewritten)
                                }
                                _ => InterfaceMemberKind::Method(rewritten),
                            }
                        }
                        InterfaceMemberKind::IndexSignature(signature) => {
                            InterfaceMemberKind::IndexSignature(IndexSignatureDeclaration {
                                span: signature.span,
                                readonly: signature.readonly,
                                parameter_name: signature.parameter_name.clone(),
                                parameter_type: self.rewrite_linked_type_node_with_parameters(
                                    &signature.parameter_type,
                                    module,
                                    &type_parameters,
                                ),
                                type_node: self.rewrite_linked_type_node_with_parameters(
                                    &signature.type_node,
                                    module,
                                    &type_parameters,
                                ),
                            })
                        }
                        InterfaceMemberKind::CallSignature(signature)
                        | InterfaceMemberKind::ConstructSignature(signature) => {
                            let mut parameters = type_parameters.clone();
                            parameters.extend(
                                signature
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| parameter.name.name.clone()),
                            );
                            let rewritten = InterfaceCallSignature {
                                span: signature.span,
                                type_parameters: signature
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| {
                                        self.rewrite_linked_type_parameter(
                                            parameter,
                                            module,
                                            &parameters,
                                        )
                                    })
                                    .collect(),
                                parameters: self.rewrite_linked_parameters(
                                    &signature.parameters,
                                    module,
                                    &parameters,
                                ),
                                return_type: self.rewrite_linked_type_node_with_parameters(
                                    &signature.return_type,
                                    module,
                                    &parameters,
                                ),
                            };
                            if matches!(member.kind, InterfaceMemberKind::CallSignature(_)) {
                                InterfaceMemberKind::CallSignature(rewritten)
                            } else {
                                InterfaceMemberKind::ConstructSignature(rewritten)
                            }
                        }
                        InterfaceMemberKind::Return(return_type) => {
                            InterfaceMemberKind::Return(TypeReturnDeclaration {
                                span: return_type.span,
                                type_node: self.rewrite_linked_type_node_with_parameters(
                                    &return_type.type_node,
                                    module,
                                    &type_parameters,
                                ),
                            })
                        }
                        InterfaceMemberKind::TypeAlias(alias) => InterfaceMemberKind::TypeAlias(
                            self.rewrite_linked_type_alias(alias, module),
                        ),
                    };
                    InterfaceMember {
                        span: member.span,
                        annotations: member.annotations.clone(),
                        kind,
                    }
                })
                .collect(),
        }
    }

    fn rewrite_linked_enum(
        &self,
        enum_declaration: &EnumDeclaration,
        module: &LinkedModule,
    ) -> EnumDeclaration {
        let type_parameters = enum_declaration
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        EnumDeclaration {
            span: enum_declaration.span,
            annotations: enum_declaration.annotations.clone(),
            name: enum_declaration.name.clone(),
            type_parameters: enum_declaration
                .type_parameters
                .iter()
                .map(|parameter| {
                    self.rewrite_linked_type_parameter(parameter, module, &type_parameters)
                })
                .collect(),
            members: enum_declaration
                .members
                .iter()
                .map(|member| EnumMember {
                    span: member.span,
                    name: member.name.clone(),
                    type_arguments: member
                        .type_arguments
                        .iter()
                        .map(|argument| {
                            self.rewrite_linked_type_node_with_parameters(
                                argument,
                                module,
                                &type_parameters,
                            )
                        })
                        .collect(),
                    fields: member.fields.as_ref().map(|fields| {
                        fields
                            .iter()
                            .map(|field| EnumMemberField {
                                span: field.span,
                                name: field.name.clone(),
                                type_node: self.rewrite_linked_type_node_with_parameters(
                                    &field.type_node,
                                    module,
                                    &type_parameters,
                                ),
                            })
                            .collect()
                    }),
                    initializer: member.initializer.clone(),
                })
                .collect(),
        }
    }

    fn rewrite_linked_type_alias(
        &self,
        alias: &TypeAliasDeclaration,
        module: &LinkedModule,
    ) -> TypeAliasDeclaration {
        let type_parameters = alias
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        TypeAliasDeclaration {
            span: alias.span,
            annotations: alias.annotations.clone(),
            name: alias.name.clone(),
            type_parameters: alias
                .type_parameters
                .iter()
                .map(|parameter| {
                    self.rewrite_linked_type_parameter(parameter, module, &type_parameters)
                })
                .collect(),
            type_node: self.rewrite_linked_type_node_with_parameters(
                &alias.type_node,
                module,
                &type_parameters,
            ),
        }
    }

    fn rewrite_linked_expression(&self, expression: &Expression) -> Option<Expression> {
        let kind = match &expression.kind {
            ExpressionKind::NumberLiteral(value) => ExpressionKind::NumberLiteral(value.clone()),
            ExpressionKind::StringLiteral(value) => ExpressionKind::StringLiteral(value.clone()),
            ExpressionKind::BigIntLiteral(value) => ExpressionKind::BigIntLiteral(value.clone()),
            ExpressionKind::BooleanLiteral(value) => ExpressionKind::BooleanLiteral(*value),
            ExpressionKind::NullLiteral => ExpressionKind::NullLiteral,
            ExpressionKind::UndefinedLiteral => ExpressionKind::UndefinedLiteral,
            ExpressionKind::Template(template) => ExpressionKind::Template(template.clone()),
            ExpressionKind::ArrayLiteral(elements) => ExpressionKind::ArrayLiteral(
                elements
                    .iter()
                    .map(|element| match element {
                        ArrayElement::Expression(inner) => self
                            .rewrite_linked_expression(inner)
                            .map(ArrayElement::Expression),
                        ArrayElement::Spread(spread) => Some(ArrayElement::Spread(SpreadElement {
                            span: spread.span,
                            argument: Box::new(self.rewrite_linked_expression(&spread.argument)?),
                        })),
                        ArrayElement::Hole => Some(ArrayElement::Hole),
                    })
                    .collect::<Option<Vec<_>>>()?,
            ),
            ExpressionKind::Parenthesized(inner) => {
                ExpressionKind::Parenthesized(Box::new(self.rewrite_linked_expression(inner)?))
            }
            _ => return None,
        };
        Some(Expression {
            span: expression.span,
            kind,
        })
    }

    fn predeclare_variable(&mut self, variable: &VariableStatement) {
        let kind = match variable.kind {
            VariableKind::Let => BindingKind::Let,
            VariableKind::Const => BindingKind::Const,
        };
        for declaration in &variable.declarations {
            self.declare_binding_pattern(&declaration.pattern, kind, false);
            if let Some(type_node) = &declaration.type_node {
                let type_id = self.static_type_for_annotation(type_node);
                if let Some(identifier) = declaration.pattern.as_identifier() {
                    self.set_binding_type(&identifier.name, type_id);
                }
            }
        }
    }

    fn ensure_binding_pattern_declared(&mut self, pattern: &BindingPattern, kind: BindingKind) {
        match pattern {
            BindingPattern::Identifier(identifier) => {
                if !self.current_scope_contains(&identifier.name) {
                    self.declare(identifier, kind, false);
                }
            }
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding { pattern, .. } => {
                            self.ensure_binding_pattern_declared(pattern, kind);
                        }
                        ArrayBindingElement::Hole(_) => {}
                        ArrayBindingElement::Rest(rest) => {
                            self.ensure_binding_pattern_declared(&rest.pattern, kind);
                        }
                    }
                }
            }
        }
    }

    fn declare(&mut self, name: &Identifier, kind: BindingKind, initialized: bool) -> bool {
        let existing = self
            .scopes
            .last()
            .and_then(|scope| scope.values.get(&name.name))
            .copied();

        if let Some(existing) = existing {
            if value_declarations_merge(existing.kind, kind) {
                let binding = self
                    .scopes
                    .last_mut()
                    .and_then(|scope| scope.values.get_mut(&name.name))
                    .expect("existing binding");
                match (existing.kind, kind) {
                    (BindingKind::Class, _) => {}
                    (_, BindingKind::Class) => {
                        binding.kind = BindingKind::Class;
                        binding.initialized = initialized;
                    }
                    _ => {
                        binding.initialized |= initialized;
                    }
                }
                return true;
            }
            self.diagnostics.push(Diagnostic::error(
                name.span,
                format!("duplicate binding `{}`", name.name),
            ));
            return false;
        }

        let scope = self.scopes.last_mut().expect("scope exists");
        let scope_id = scope.id;
        scope.values.insert(
            name.name.clone(),
            Binding {
                kind,
                initialized,
                scope_id,
                type_id: None,
                constructible: false,
            },
        );
        true
    }

    fn declare_type_name(
        &mut self,
        name: &Identifier,
        kind: TypeBindingKind,
        arity: Option<TypeArity>,
    ) -> bool {
        let scope = self.scopes.last_mut().expect("scope exists");
        if let Some(existing) = scope.types.get(&name.name).cloned() {
            if type_declarations_merge(existing.kind, kind) {
                if kind == TypeBindingKind::Class || existing.kind != TypeBindingKind::Class {
                    let binding = scope
                        .types
                        .get_mut(&name.name)
                        .expect("type binding exists");
                    if kind == TypeBindingKind::Class {
                        binding.kind = TypeBindingKind::Class;
                    }
                    if binding.arity.is_some() && arity.is_some() && binding.arity != arity {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            name.span,
                            "type-parameter-mismatch",
                            format!(
                                "declaration `{}` merges different generic parameter lists",
                                name.name
                            ),
                        ));
                    }
                    if binding.arity.is_none() {
                        binding.arity = arity;
                    }
                }
                return true;
            }
            self.diagnostics.push(Diagnostic::error(
                name.span,
                format!(
                    "duplicate type declaration `{}`; first declared at byte {}",
                    name.name, existing.span.start
                ),
            ));
            return false;
        }
        scope.types.insert(
            name.name.clone(),
            TypeBinding {
                span: name.span,
                kind,
                arity,
                canonical: None,
            },
        );
        true
    }

    fn set_type_binding_canonical(&mut self, name: &str, canonical: Option<String>) {
        if let Some(binding) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.types.get_mut(name))
        {
            binding.canonical = canonical;
        }
    }

    fn record_type_alias(&mut self, type_alias: &TypeAliasDeclaration) {
        let scope = self.scopes.last_mut().expect("scope exists");
        scope
            .type_aliases
            .entry(type_alias.name.name.clone())
            .or_insert_with(|| type_alias.clone());
    }

    fn lookup_type_alias(&self, name: &str) -> Option<TypeAliasDeclaration> {
        self.local_type_aliases
            .iter()
            .rev()
            .find_map(|aliases| aliases.get(name).cloned())
            .or_else(|| {
                self.scopes
                    .iter()
                    .rev()
                    .find_map(|scope| scope.type_aliases.get(name).cloned())
            })
            .or_else(|| self.qualified_type_aliases.get(name).cloned())
    }

    fn record_generic_type_parameters(&mut self, name: &str, parameters: &[TypeParameter]) {
        if parameters.is_empty() {
            return;
        }
        let scope = self.scopes.last_mut().expect("scope exists");
        scope
            .generic_type_parameters
            .entry(name.to_owned())
            .or_insert_with(|| parameters.to_vec());
    }

    fn lookup_generic_type_parameters(&self, name: &str) -> Option<Vec<TypeParameter>> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.generic_type_parameters.get(name).cloned())
    }

    fn record_qualified_type(
        &mut self,
        name: &Identifier,
        kind: TypeBindingKind,
        arity: Option<TypeArity>,
    ) {
        if self.namespace_path.is_empty() {
            return;
        }
        let qualified = format!("{}.{}", self.namespace_path.join("."), name.name);
        let canonical = qualified.clone();
        self.qualified_types.insert(
            qualified,
            TypeBinding {
                span: name.span,
                kind,
                arity,
                canonical: Some(canonical),
            },
        );
    }

    fn record_namespace_path(&mut self, segments: &[Identifier]) {
        let mut path = self.namespace_path.clone();
        path.extend(segments.iter().map(|segment| segment.name.clone()));
        if path.is_empty() {
            return;
        }
        let name = path.join(".");
        let span = segments
            .first()
            .map_or_else(|| Span::new(0, 0), |segment| segment.span);
        self.qualified_types.insert(
            name.clone(),
            TypeBinding {
                span,
                kind: TypeBindingKind::Namespace,
                arity: None,
                canonical: Some(name),
            },
        );
    }

    fn declaration_canonical_name(&self, name: &str) -> String {
        if self.namespace_path.is_empty() {
            name.to_owned()
        } else {
            join_namespace_path(&self.namespace_path.join("."), name)
        }
    }

    fn register_class(
        &mut self,
        class_name: &str,
        is_abstract: bool,
        extends: Option<&ClassHeritage>,
        type_parameters: &[TypeParameter],
        implements: &[TypeNode],
        members: &[ClassMember],
    ) {
        let mut readonly_fields = HashSet::new();
        let mut static_readonly_fields = HashSet::new();
        let mut instance_members = HashSet::new();
        let mut static_members = HashSet::new();
        let mut instance_access = HashMap::new();
        let mut static_access = HashMap::new();
        let mut constructor_access = None;
        let mut constructor_signatures = Vec::new();
        let mut instance_properties = HashMap::new();
        let mut static_properties = HashMap::new();
        let mut instance_methods: HashMap<String, Vec<CallableContract>> = HashMap::new();
        let mut static_methods: HashMap<String, Vec<CallableContract>> = HashMap::new();
        let mut constructors = Vec::new();
        for member in members {
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    if let Some(name) = member_name_key(&field.name) {
                        let access = MemberAccess::from_modifier(field.modifiers.access);
                        if field.modifiers.is_static {
                            static_members.insert(name.clone());
                            static_access.insert(name.clone(), access);
                            static_properties.insert(
                                name.clone(),
                                PropertyContract {
                                    span: field.span,
                                    type_node: field.type_node.clone(),
                                    initializer: field.initializer.clone(),
                                    readonly: field.modifiers.is_readonly,
                                    optional: field.optional,
                                },
                            );
                        } else {
                            instance_members.insert(name.clone());
                            instance_access.insert(name.clone(), access);
                            instance_properties.insert(
                                name.clone(),
                                PropertyContract {
                                    span: field.span,
                                    type_node: field.type_node.clone(),
                                    initializer: field.initializer.clone(),
                                    readonly: field.modifiers.is_readonly,
                                    optional: field.optional,
                                },
                            );
                            if field.modifiers.is_readonly {
                                readonly_fields.insert(name.clone());
                            }
                        }
                        if field.modifiers.is_static && field.modifiers.is_readonly {
                            static_readonly_fields.insert(name);
                        }
                    }
                }
                ClassMemberKind::Method(method) => {
                    if let Some(name) = member_name_key(&method.name) {
                        let access = MemberAccess::from_modifier(method.modifiers.access);
                        let contract = callable_contract(
                            method.span,
                            access,
                            &method.type_parameters,
                            &method.parameters,
                            method.return_type.as_ref(),
                            false,
                            method.is_async,
                            false,
                        );
                        if method.modifiers.is_static {
                            static_members.insert(name.clone());
                            static_access.insert(name, access);
                            static_methods
                                .entry(member_name_key(&method.name).expect("method name is known"))
                                .or_default()
                                .push(contract);
                        } else {
                            instance_members.insert(name.clone());
                            instance_access.insert(name, access);
                            instance_methods
                                .entry(member_name_key(&method.name).expect("method name is known"))
                                .or_default()
                                .push(contract);
                        }
                    }
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    if let Some(name) = member_name_key(&accessor.name) {
                        let access = MemberAccess::from_modifier(accessor.modifiers.access);
                        let is_getter = matches!(member.kind, ClassMemberKind::Getter(_));
                        if accessor.modifiers.is_static {
                            static_members.insert(name.clone());
                            static_access.insert(name.clone(), access);
                            let property =
                                static_properties
                                    .entry(name)
                                    .or_insert_with(|| PropertyContract {
                                        span: accessor.span,
                                        type_node: if is_getter {
                                            accessor.return_type.clone()
                                        } else {
                                            accessor
                                                .parameters
                                                .first()
                                                .and_then(|parameter| parameter.type_node.clone())
                                        },
                                        initializer: None,
                                        readonly: is_getter,
                                        optional: false,
                                    });
                            if !is_getter {
                                property.readonly = false;
                            }
                        } else {
                            instance_members.insert(name.clone());
                            instance_access.insert(name.clone(), access);
                            let property = instance_properties.entry(name).or_insert_with(|| {
                                PropertyContract {
                                    span: accessor.span,
                                    type_node: if is_getter {
                                        accessor.return_type.clone()
                                    } else {
                                        accessor
                                            .parameters
                                            .first()
                                            .and_then(|parameter| parameter.type_node.clone())
                                    },
                                    initializer: None,
                                    readonly: is_getter,
                                    optional: false,
                                }
                            });
                            if !is_getter {
                                property.readonly = false;
                            }
                        }
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    let access = MemberAccess::from_modifier(constructor.modifiers.access);
                    constructor_access = Some(match (constructor_access, access) {
                        (Some(MemberAccess::Private), _) | (_, MemberAccess::Private) => {
                            MemberAccess::Private
                        }
                        (Some(MemberAccess::Protected), _) | (_, MemberAccess::Protected) => {
                            MemberAccess::Protected
                        }
                        _ => MemberAccess::Public,
                    });
                    constructor_signatures.push(function_signature(&constructor.parameters));
                    constructors.push(callable_contract(
                        constructor.span,
                        access,
                        &constructor.type_parameters,
                        &constructor.parameters,
                        None,
                        false,
                        false,
                        true,
                    ));
                    for parameter in &constructor.parameters {
                        if let Some(identifier) = parameter.pattern.as_identifier() {
                            if parameter.modifiers.iter().any(|modifier| {
                                matches!(
                                    modifier,
                                    ParameterModifier::Public
                                        | ParameterModifier::Private
                                        | ParameterModifier::Protected
                                        | ParameterModifier::Readonly
                                )
                            }) {
                                instance_members.insert(identifier.name.clone());
                                instance_access
                                    .insert(identifier.name.clone(), parameter_access(parameter));
                            }
                            if parameter
                                .modifiers
                                .iter()
                                .any(|modifier| matches!(modifier, ParameterModifier::Readonly))
                            {
                                readonly_fields.insert(identifier.name.clone());
                            }
                            if parameter.modifiers.iter().any(|modifier| {
                                matches!(
                                    modifier,
                                    ParameterModifier::Public
                                        | ParameterModifier::Private
                                        | ParameterModifier::Protected
                                        | ParameterModifier::Readonly
                                )
                            }) {
                                instance_properties.insert(
                                    identifier.name.clone(),
                                    PropertyContract {
                                        span: parameter.span,
                                        type_node: parameter.type_node.clone(),
                                        initializer: parameter.default_value.clone(),
                                        readonly: parameter.modifiers.iter().any(|modifier| {
                                            matches!(modifier, ParameterModifier::Readonly)
                                        }),
                                        optional: parameter.optional
                                            || parameter.default_value.is_some(),
                                    },
                                );
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let bases: Vec<String> = extends
            .and_then(|heritage| match heritage {
                ClassHeritage::Type(type_node) => self.canonical_type_node_name(type_node),
                ClassHeritage::Expression(expression) => {
                    direct_identifier(expression).map(|identifier| identifier.name.clone())
                }
            })
            .into_iter()
            .collect();
        let base_types = extends
            .and_then(|heritage| match heritage {
                ClassHeritage::Type(type_node) => Some(type_node.clone()),
                ClassHeritage::Expression(_) => None,
            })
            .into_iter()
            .collect::<Vec<_>>();
        self.class_definitions.insert(class_name.to_owned());
        let mut implemented_interfaces = Vec::new();
        let mut implemented_std_interfaces = Vec::new();
        for interface_type in implements {
            self.collect_expanded_interface_names(
                interface_type,
                &mut implemented_interfaces,
                &mut HashSet::new(),
            );
            self.collect_std_interface_names(
                interface_type,
                &mut implemented_std_interfaces,
                &mut HashSet::new(),
            );
        }
        let info = self.classes.entry(class_name.to_owned()).or_default();
        info.readonly_fields.extend(readonly_fields);
        info.static_readonly_fields.extend(static_readonly_fields);
        info.bases.extend(bases);
        info.base_types.extend(base_types);
        info.implemented_interface_types
            .extend(implements.iter().cloned());
        info.instance_members.extend(instance_members);
        info.static_members.extend(static_members);
        info.instance_access.extend(instance_access);
        info.static_access.extend(static_access);
        if info.type_parameters.is_empty() {
            info.type_parameters = type_parameters.to_vec();
        }
        for interface in implemented_interfaces {
            if !info.implemented_interfaces.contains(&interface) {
                info.implemented_interfaces.push(interface);
            }
        }
        for interface in implemented_std_interfaces {
            if !info.implemented_std_interfaces.contains(&interface) {
                info.implemented_std_interfaces.push(interface);
            }
        }
        info.instance_properties.extend(instance_properties);
        info.static_properties.extend(static_properties);
        for (name, contracts) in instance_methods {
            let entry = info.instance_methods.entry(name).or_default();
            for contract in contracts {
                if !entry.contains(&contract) {
                    entry.push(contract);
                }
            }
        }
        for (name, contracts) in static_methods {
            let entry = info.static_methods.entry(name).or_default();
            for contract in contracts {
                if !entry.contains(&contract) {
                    entry.push(contract);
                }
            }
        }
        for constructor in constructors {
            if !info.constructors.contains(&constructor) {
                info.constructors.push(constructor);
            }
        }
        if constructor_access.is_some() {
            info.constructor_access = constructor_access;
        }
        for signature in constructor_signatures {
            if !info.constructor_signatures.contains(&signature) {
                info.constructor_signatures.push(signature);
            }
        }
        info.is_abstract |= is_abstract;
    }

    fn register_enum(&mut self, enum_declaration: &EnumDeclaration) {
        let info = self
            .enums
            .entry(enum_declaration.name.name.clone())
            .or_default();
        for member in &enum_declaration.members {
            info.members.insert(member.name.name.clone());
            if let Some(fields) = &member.fields {
                info.payload_arities
                    .insert(member.name.name.clone(), fields.len());
                info.payload_fields.insert(
                    member.name.name.clone(),
                    fields.iter().map(|field| field.type_node.clone()).collect(),
                );
            } else if member.initializer.is_none() {
                info.transparent_types.push(TypeNode {
                    span: member.span,
                    kind: TypeNodeKind::Named {
                        name: member.name.clone(),
                        arguments: member.type_arguments.clone(),
                    },
                });
            }
        }
        if info.type_parameters.is_empty() {
            info.type_parameters = enum_declaration.type_parameters.clone();
        }
        if info.type_parameter_names.is_empty() {
            info.type_parameter_names = enum_declaration
                .type_parameters
                .iter()
                .map(|parameter| parameter.name.name.clone())
                .collect();
        }
    }

    fn register_interface(&mut self, interface: &InterfaceDeclaration) {
        if self.has_builtin_transparent_annotation(&interface.annotations) {
            self.transparent_interfaces.insert(
                interface.name.name.clone(),
                TransparentInterface {
                    type_parameters: interface.type_parameters.clone(),
                    constraints: interface.extends.clone(),
                },
            );
            return;
        }
        if interface.type_computation.is_some()
            || interface.members.iter().any(|member| {
                matches!(
                    member.kind,
                    InterfaceMemberKind::Return(_) | InterfaceMemberKind::TypeAlias(_)
                )
            })
        {
            self.type_computations
                .insert(interface.name.name.clone(), interface.clone());
        }
        let mut readonly_fields = HashSet::new();
        let mut instance_members = HashSet::new();
        let mut instance_access = HashMap::new();
        let mut properties = HashMap::new();
        let mut methods: HashMap<String, Vec<CallableContract>> = HashMap::new();
        let mut default_methods: HashMap<String, Vec<CallableContract>> = HashMap::new();
        let mut contract = InterfaceContract::default();
        for member in &interface.members {
            match &member.kind {
                InterfaceMemberKind::Field(field) => {
                    if let Some(name) = member_name_key(&field.name) {
                        instance_members.insert(name.clone());
                        instance_access.insert(name.clone(), MemberAccess::Public);
                        if field.modifiers.is_readonly {
                            readonly_fields.insert(name.clone());
                        }
                        properties.insert(
                            name.clone(),
                            PropertyContract {
                                span: field.span,
                                type_node: Some(field.type_node.clone()),
                                initializer: None,
                                readonly: field.modifiers.is_readonly,
                                optional: field.optional,
                            },
                        );
                        if !field.optional {
                            contract.required_members.insert(name);
                        }
                    }
                }
                InterfaceMemberKind::Method(method) => {
                    if let Some(name) = member_name_key(&method.name) {
                        instance_members.insert(name.clone());
                        instance_access.insert(name.clone(), MemberAccess::Public);
                        if method.body.is_none() && !method.optional {
                            contract.required_members.insert(name.clone());
                        }
                        let contract = callable_contract(
                            method.span,
                            MemberAccess::Public,
                            &method.type_parameters,
                            &method.parameters,
                            method.return_type.as_ref(),
                            method.optional,
                            method.is_async,
                            false,
                        );
                        methods
                            .entry(name.clone())
                            .or_default()
                            .push(contract.clone());
                        if method.body.is_some() {
                            default_methods.entry(name).or_default().push(contract);
                        }
                    }
                }
                InterfaceMemberKind::Getter(method) | InterfaceMemberKind::Setter(method) => {
                    if let Some(name) = member_name_key(&method.name) {
                        instance_members.insert(name.clone());
                        instance_access.insert(name.clone(), MemberAccess::Public);
                        if method.body.is_none() && !method.optional {
                            contract.required_members.insert(name.clone());
                        }
                        let is_getter = matches!(member.kind, InterfaceMemberKind::Getter(_));
                        let property = properties.entry(name).or_insert_with(|| PropertyContract {
                            span: method.span,
                            type_node: if is_getter {
                                method.return_type.clone()
                            } else {
                                method
                                    .parameters
                                    .first()
                                    .and_then(|parameter| parameter.type_node.clone())
                            },
                            initializer: None,
                            readonly: is_getter,
                            optional: method.optional,
                        });
                        if !is_getter {
                            property.readonly = false;
                        }
                    }
                }
                InterfaceMemberKind::IndexSignature(signature) if signature.readonly => {
                    readonly_fields.insert(format!("[{}]", signature.parameter_name.name));
                    contract.unsupported = true;
                }
                InterfaceMemberKind::CallSignature(signature) => {
                    contract.call_signatures.push(callable_contract(
                        signature.span,
                        MemberAccess::Public,
                        &signature.type_parameters,
                        &signature.parameters,
                        Some(&signature.return_type),
                        false,
                        false,
                        false,
                    ));
                }
                InterfaceMemberKind::ConstructSignature(signature) => {
                    contract.construct_signatures.push(callable_contract(
                        signature.span,
                        MemberAccess::Public,
                        &signature.type_parameters,
                        &signature.parameters,
                        Some(&signature.return_type),
                        false,
                        false,
                        true,
                    ));
                }
                InterfaceMemberKind::IndexSignature(_)
                | InterfaceMemberKind::Return(_)
                | InterfaceMemberKind::TypeAlias(_) => {
                    contract.unsupported = true;
                }
            }
        }
        let is_construct_interface = !contract.construct_signatures.is_empty();
        if is_construct_interface {
            contract.static_properties = properties;
            contract.static_methods = methods;
            contract.required_members.clear();
            contract.properties.clear();
            contract.methods.clear();
            contract.default_methods.clear();
        } else {
            contract.properties = properties;
            contract.methods = methods;
            contract.default_methods = default_methods;
        }
        contract.bases = interface
            .extends
            .iter()
            .filter_map(type_node_type_name)
            .collect();
        contract.base_types = interface.extends.clone();
        contract.type_parameters = interface.type_parameters.clone();
        let info = self.classes.entry(interface.name.name.clone()).or_default();
        info.bases.extend(contract.bases.iter().cloned());
        if is_construct_interface {
            info.static_readonly_fields.extend(readonly_fields);
            info.static_members
                .extend(contract.static_properties.keys().cloned());
            info.static_members
                .extend(contract.static_methods.keys().cloned());
            for name in contract.static_properties.keys() {
                info.static_access
                    .insert(name.clone(), MemberAccess::Public);
            }
            for name in contract.static_methods.keys() {
                info.static_access
                    .insert(name.clone(), MemberAccess::Public);
            }
            info.static_properties
                .extend(contract.static_properties.clone());
            for (name, signatures) in &contract.static_methods {
                info.static_methods
                    .entry(name.clone())
                    .or_default()
                    .extend(signatures.iter().cloned());
            }
        } else {
            info.readonly_fields.extend(readonly_fields);
            info.instance_members.extend(instance_members);
            info.instance_access.extend(instance_access);
            info.instance_properties.extend(contract.properties.clone());
            for (name, signatures) in &contract.methods {
                info.instance_methods
                    .entry(name.clone())
                    .or_default()
                    .extend(signatures.iter().cloned());
            }
        }
        if info.type_parameters.is_empty() {
            info.type_parameters = contract.type_parameters.clone();
        }

        let merged = self
            .interfaces
            .entry(interface.name.name.clone())
            .or_default();
        merged.required_members.extend(contract.required_members);
        merged.bases.extend(contract.bases);
        merged.base_types.extend(contract.base_types);
        if merged.type_parameters.is_empty() {
            merged.type_parameters = contract.type_parameters;
        }
        merged.properties.extend(contract.properties);
        merged.static_properties.extend(contract.static_properties);
        for (name, signatures) in contract.methods {
            merged.methods.entry(name).or_default().extend(signatures);
        }
        for (name, signatures) in contract.static_methods {
            merged
                .static_methods
                .entry(name)
                .or_default()
                .extend(signatures);
        }
        merged.call_signatures.extend(contract.call_signatures);
        merged
            .construct_signatures
            .extend(contract.construct_signatures);
        for (name, signatures) in contract.default_methods {
            merged
                .default_methods
                .entry(name)
                .or_default()
                .extend(signatures);
        }
        merged.unsupported |= contract.unsupported;
    }

    fn has_builtin_transparent_annotation(&self, annotations: &[Annotation]) -> bool {
        annotations.iter().any(|annotation| {
            self.annotation_semantics
                .is_builtin_macro_annotation(annotation, BuiltinMacro::Transparent)
        })
    }

    fn check_implements_contracts(&mut self, class_name: &str, implements: &[TypeNode]) {
        if implements.is_empty() || class_name.is_empty() {
            return;
        }

        let mut members = HashSet::new();
        let mut public_members = HashSet::new();
        if !self.collect_class_members(
            class_name,
            &mut members,
            &mut public_members,
            &mut HashSet::new(),
        ) {
            return;
        }

        let mut interface_types = Vec::new();
        for interface_type in implements {
            let mut expanded = Vec::new();
            let mut invalid = false;
            self.collect_object_interface_constraints(
                interface_type,
                &mut expanded,
                &mut invalid,
                false,
            );
            if invalid {
                self.diagnostics.push(Diagnostic::error_with_code(
                    interface_type.span,
                    "implements-transparent-invalid",
                    "a class may only implement transparent constraints that expand to ordinary object interfaces",
                ));
            } else {
                interface_types.extend(expanded);
            }
        }

        for interface_type in &interface_types {
            let mut required_members = HashMap::new();
            let mut unsupported = false;
            if !self.collect_interface_requirements(
                interface_type,
                &HashMap::new(),
                &mut required_members,
                &mut unsupported,
                &mut HashSet::new(),
            ) || unsupported
            {
                continue;
            }
            for (member, origin) in required_members {
                if !members.contains(&member) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        interface_type.span,
                        "implements-member-missing",
                        format!(
                            "class `{class_name}` does not implement required member `{member}` from interface `{origin}`"
                        ),
                    ));
                } else if !public_members.contains(&member) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        interface_type.span,
                        "implements-member-not-public",
                        format!(
                            "class `{class_name}` must implement interface member `{member}` as a public member"
                        ),
                    ));
                }
            }
            self.check_implements_member_types(class_name, interface_type);
        }

        for interface_type in implements {
            if self
                .std_interface_name_from_type_node(interface_type)
                .is_some()
            {
                self.check_implements_member_types(class_name, interface_type);
            }
        }
    }

    fn expanded_transparent_constraints(&self, type_node: &TypeNode) -> Option<Vec<TypeNode>> {
        let canonical = self.canonical_type_node_name(type_node)?;
        if canonical == "Intersection" {
            return Some(type_node_arguments(type_node).to_vec());
        }
        let transparent = self.transparent_interfaces.get(&canonical)?;
        let arguments = type_node_arguments(type_node);
        let mut substitutions = HashMap::new();
        for (index, parameter) in transparent.type_parameters.iter().enumerate() {
            let argument = arguments.get(index).or(parameter.default.as_ref())?.clone();
            substitutions.insert(parameter.name.name.clone(), argument);
        }
        Some(
            transparent
                .constraints
                .iter()
                .map(|constraint| substitute_transparent_constraint(constraint, &substitutions))
                .collect(),
        )
    }

    fn collect_expanded_interface_names(
        &self,
        type_node: &TypeNode,
        names: &mut Vec<String>,
        visited: &mut HashSet<String>,
    ) {
        if let Some(constraints) = self.expanded_transparent_constraints(type_node) {
            for constraint in constraints {
                self.collect_expanded_interface_names(&constraint, names, visited);
            }
            return;
        }
        if let Some(canonical) = self.std_interface_name_from_type_node(type_node) {
            if visited.insert(canonical.to_owned()) {
                names.push(canonical.to_owned());
            }
            return;
        }
        let Some(name) = self.canonical_type_node_name(type_node) else {
            return;
        };
        if self.interfaces.contains_key(&name) {
            if visited.insert(name.clone()) {
                names.push(name);
            }
        } else if let Some(canonical) = self.canonical_type_name(&name) {
            if crate::stdlib::is_interface_name(canonical) && visited.insert(canonical.to_owned()) {
                names.push(canonical.to_owned());
            }
        }
    }

    fn std_interface_name_from_type_node(&self, type_node: &TypeNode) -> Option<&'static str> {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => self.std_interface_name_from_binding(&name.name),
            TypeNodeKind::Qualified { name, .. } => {
                if name.segments.len() != 2 {
                    return None;
                }
                let namespace = self.std_namespaces.get(&name.segments[0].name)?;
                let export = namespace
                    .exports
                    .iter()
                    .find(|export| export.name == name.segments[1].name)?;
                stdlib::is_interface_name(export.name).then_some(export.name)
            }
            TypeNodeKind::Parenthesized(inner) => self.std_interface_name_from_type_node(inner),
            _ => None,
        }
    }

    fn std_interface_name_from_binding(&self, name: &str) -> Option<&'static str> {
        if self.interfaces.contains_key(name) || self.classes.contains_key(name) {
            return None;
        }
        let binding = self.lookup_type_binding(name)?;
        let canonical = binding.canonical?;
        stdlib::export_by_name(&canonical)
            .filter(|export| stdlib::is_interface_name(export.name))
            .map(|export| export.name)
    }

    fn collect_std_interface_names(
        &self,
        type_node: &TypeNode,
        names: &mut Vec<String>,
        visited: &mut HashSet<String>,
    ) {
        if let Some(canonical) = self.std_interface_name_from_type_node(type_node) {
            if visited.insert(canonical.to_owned()) {
                names.push(canonical.to_owned());
            }
            return;
        }
        if let Some(constraints) = self.expanded_transparent_constraints(type_node) {
            for constraint in constraints {
                self.collect_std_interface_names(&constraint, names, visited);
            }
            return;
        }
        let Some(name) = self.canonical_type_node_name(type_node) else {
            return;
        };
        let Some(contract) = self.interfaces.get(&name) else {
            return;
        };
        if !visited.insert(format!("interface:{name}")) {
            return;
        }
        for base in &contract.base_types {
            self.collect_std_interface_names(base, names, visited);
        }
    }

    fn class_implements_std_interface(&self, class_name: &str, interface_name: &str) -> bool {
        let mut pending = vec![class_name.to_owned()];
        let mut visited = HashSet::new();
        while let Some(class_name) = pending.pop() {
            if !visited.insert(class_name.clone()) {
                continue;
            }
            let Some(info) = self.classes.get(&class_name) else {
                continue;
            };
            if info
                .implemented_std_interfaces
                .iter()
                .any(|implemented| implemented == interface_name)
            {
                return true;
            }
            pending.extend(info.bases.iter().cloned());
        }
        false
    }

    fn interface_implements_std_protocol(&self, interface_name: &str, protocol: &str) -> bool {
        self.interface_implements_std_protocol_inner(interface_name, protocol, &mut HashSet::new())
    }

    fn interface_implements_std_protocol_inner(
        &self,
        interface_name: &str,
        protocol: &str,
        visited: &mut HashSet<String>,
    ) -> bool {
        if self.std_interface_name_from_binding(interface_name) == Some(protocol) {
            return true;
        }
        if !visited.insert(interface_name.to_owned()) {
            return false;
        }
        let Some(contract) = self.interfaces.get(interface_name) else {
            return false;
        };
        for base in &contract.base_types {
            if self.std_interface_name_from_type_node(base) == Some(protocol) {
                return true;
            }
            let Some(base_name) = self.canonical_type_node_name(base) else {
                continue;
            };
            if self.interface_implements_std_protocol_inner(&base_name, protocol, visited) {
                return true;
            }
        }
        false
    }

    fn collect_object_interface_constraints(
        &self,
        type_node: &TypeNode,
        constraints: &mut Vec<TypeNode>,
        invalid: &mut bool,
        via_transparent: bool,
    ) {
        if let Some(expanded) = self.expanded_transparent_constraints(type_node) {
            for constraint in expanded {
                self.collect_object_interface_constraints(&constraint, constraints, invalid, true);
            }
            return;
        }
        if self.std_interface_name_from_type_node(type_node).is_some() {
            return;
        }
        let Some(name) = self.canonical_type_node_name(type_node) else {
            *invalid = true;
            return;
        };
        if self.interfaces.contains_key(&name)
            && !self.transparent_interfaces.contains_key(&name)
            && !self.type_computations.contains_key(&name)
        {
            if via_transparent
                && self.interfaces.get(&name).is_some_and(|contract| {
                    contract.unsupported
                        || !contract.call_signatures.is_empty()
                        || !contract.construct_signatures.is_empty()
                })
            {
                *invalid = true;
            } else {
                constraints.push(type_node.clone());
            }
        } else if self.transparent_interfaces.contains_key(&name)
            || self.type_computations.contains_key(&name)
            || self.class_definitions.contains(&name)
            || self.enums.contains_key(&name)
            || self.canonical_type_name(&name).is_some_and(|canonical| {
                BUILTIN_TYPES.iter().any(|(name, _, _)| *name == canonical)
            })
        {
            *invalid = true;
        }
    }

    fn collect_class_members(
        &self,
        class_name: &str,
        members: &mut HashSet<String>,
        public_members: &mut HashSet<String>,
        visited: &mut HashSet<String>,
    ) -> bool {
        if !visited.insert(class_name.to_owned()) {
            return true;
        }
        if !self.class_definitions.contains(class_name) {
            return false;
        }
        let Some(info) = self.classes.get(class_name) else {
            return false;
        };
        members.extend(info.instance_members.iter().cloned());
        public_members.extend(
            info.instance_access
                .iter()
                .filter(|(_, access)| access.is_public())
                .map(|(name, _)| name.clone()),
        );
        for base in &info.bases {
            if !self.collect_class_members(base, members, public_members, visited) {
                return false;
            }
        }
        true
    }

    fn collect_interface_requirements(
        &self,
        interface_type: &TypeNode,
        outer_substitutions: &HashMap<String, TypeNode>,
        required_members: &mut HashMap<String, String>,
        unsupported: &mut bool,
        visited: &mut HashSet<String>,
    ) -> bool {
        let interface_type = substitute_transparent_constraint(interface_type, outer_substitutions);
        let Some(interface_name) = self.canonical_type_node_name(&interface_type) else {
            return true;
        };
        let Some(contract) = self.interfaces.get(&interface_name) else {
            return true;
        };
        let arguments = type_node_arguments(&interface_type);
        let resolved_arguments = contract
            .type_parameters
            .iter()
            .enumerate()
            .filter_map(|(index, parameter)| {
                arguments.get(index).or(parameter.default.as_ref()).cloned()
            })
            .collect::<Vec<_>>();
        let visit_key = format!(
            "{interface_name}<{}>",
            resolved_arguments
                .iter()
                .map(type_key)
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(visit_key) {
            return true;
        }
        for member in &contract.required_members {
            required_members
                .entry(member.clone())
                .or_insert_with(|| interface_name.clone());
        }
        *unsupported |= contract.unsupported;
        let substitutions = contract
            .type_parameters
            .iter()
            .enumerate()
            .filter_map(|(index, parameter)| {
                arguments
                    .get(index)
                    .or(parameter.default.as_ref())
                    .map(|argument| (parameter.name.name.clone(), argument.clone()))
            })
            .collect::<HashMap<_, _>>();
        for base in &contract.base_types {
            let base = substitute_transparent_constraint(base, &substitutions);
            if !self.collect_interface_requirements(
                &base,
                &HashMap::new(),
                required_members,
                unsupported,
                visited,
            ) {
                return false;
            }
        }
        true
    }

    fn check_implements_member_types(&mut self, class_name: &str, interface_type: &TypeNode) {
        if let Some(protocol) = self.std_interface_name_from_type_node(interface_type) {
            self.check_standard_protocol_implementation(class_name, protocol, interface_type);
            return;
        }
        let Some(interface_name) = self.canonical_type_node_name(interface_type) else {
            return;
        };
        let Some(contract) = self.interfaces.get(&interface_name).cloned() else {
            return;
        };
        if contract.unsupported {
            return;
        }
        let arguments = type_node_arguments(interface_type);
        let substitutions = self.resolve_type_parameter_substitutions(
            &contract.type_parameters,
            arguments,
            &HashMap::new(),
        );
        self.install_interface_default_methods(class_name, interface_type);
        self.check_interface_type_members(
            class_name,
            &interface_name,
            &contract,
            &substitutions,
            &mut HashSet::new(),
        );
    }

    fn install_interface_default_methods(&mut self, class_name: &str, interface_type: &TypeNode) {
        let Some(interface_name) = self.canonical_type_node_name(interface_type) else {
            return;
        };
        let Some(contract) = self.interfaces.get(&interface_name).cloned() else {
            return;
        };
        let arguments = type_node_arguments(interface_type);
        let substitutions = contract
            .type_parameters
            .iter()
            .enumerate()
            .filter_map(|(index, parameter)| {
                arguments
                    .get(index)
                    .or(parameter.default.as_ref())
                    .cloned()
                    .map(|argument| (parameter.name.name.clone(), argument))
            })
            .collect::<HashMap<_, _>>();

        for (member_name, methods) in contract.default_methods.clone() {
            if self.find_member(class_name, &member_name, false).is_some() {
                continue;
            }
            let mut substituted = Vec::new();
            for mut method in methods {
                for parameter in &mut method.parameters {
                    if let Some(type_node) = parameter.type_node.as_mut() {
                        *type_node = substitute_type_node(type_node, &substitutions);
                    }
                }
                if let Some(return_type) = method.return_type.as_mut() {
                    *return_type = substitute_type_node(return_type, &substitutions);
                }
                substituted.push(method);
            }
            let Some(info) = self.classes.get_mut(class_name) else {
                return;
            };
            info.instance_members.insert(member_name.clone());
            info.instance_access
                .entry(member_name.clone())
                .or_insert(MemberAccess::Public);
            info.instance_methods
                .entry(member_name)
                .or_default()
                .extend(substituted);
        }

        for base_type in &contract.base_types {
            if self.std_interface_name_from_type_node(base_type).is_some() {
                continue;
            }
            let base_type = substitute_type_node(base_type, &substitutions);
            self.install_interface_default_methods(class_name, &base_type);
        }
    }

    fn check_interface_type_members(
        &mut self,
        class_name: &str,
        interface_name: &str,
        contract: &InterfaceContract,
        substitutions: &HashMap<String, usize>,
        visited: &mut HashSet<String>,
    ) {
        if !visited.insert(interface_name.to_owned()) || contract.unsupported {
            return;
        }

        for (member_name, property) in contract.properties.clone() {
            let Some(contract_member) =
                self.class_member_contract(class_name, &member_name, &mut HashSet::new())
            else {
                continue;
            };
            match contract_member {
                ClassMemberContract::Property(class_property) => {
                    self.check_interface_property_contract(
                        class_name,
                        interface_name,
                        &member_name,
                        &property,
                        &class_property,
                        substitutions,
                    );
                }
                ClassMemberContract::Method(_) => {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        property.span,
                        "implements-member-type",
                        format!(
                            "interface member `{interface_name}.{member_name}` is a property, but class `{class_name}` implements it as a method"
                        ),
                    ));
                }
            }
        }

        for (member_name, interface_methods) in contract.methods.clone() {
            let Some(contract_member) =
                self.class_member_contract(class_name, &member_name, &mut HashSet::new())
            else {
                continue;
            };
            match contract_member {
                ClassMemberContract::Property(_) => {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        interface_methods
                            .first()
                            .map_or(Span::new(0, 0), |method| method.span),
                        "implements-member-type",
                        format!(
                            "interface member `{interface_name}.{member_name}` is a method, but class `{class_name}` implements it as a property"
                        ),
                    ));
                }
                ClassMemberContract::Method(class_methods) => {
                    for interface_method in &interface_methods {
                        let compatibility = self.interface_method_compatibility(
                            interface_method,
                            &class_methods,
                            substitutions,
                        );
                        if compatibility == ContractCompatibility::Mismatch {
                            let member_span = class_methods
                                .first()
                                .map_or(interface_method.span, |method| method.span);
                            self.diagnostics.push(Diagnostic::error_with_code(
                                member_span,
                                "implements-member-type",
                                format!(
                                    "class `{class_name}` method `{member_name}` is not compatible with interface `{interface_name}.{member_name}`"
                                ),
                            ));
                        }
                    }
                }
            }
        }

        for base_type in &contract.base_types {
            if let Some(protocol) = self.std_interface_name_from_type_node(base_type) {
                self.check_standard_protocol_base_implementation(
                    class_name,
                    protocol,
                    base_type,
                    substitutions,
                );
                continue;
            }
            let Some(base_type_id) = self.static_type_for_annotation_inner(
                base_type,
                substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            let Some((base_name, base_arguments)) = self.interface_type_parts(base_type_id) else {
                continue;
            };
            let Some(base_contract) = self.interfaces.get(&base_name).cloned() else {
                continue;
            };
            let base_substitutions = base_contract
                .type_parameters
                .iter()
                .zip(base_arguments)
                .map(|(parameter, argument)| (parameter.name.name.clone(), argument))
                .collect::<HashMap<_, _>>();
            self.check_interface_type_members(
                class_name,
                &base_name,
                &base_contract,
                &base_substitutions,
                visited,
            );
        }
    }

    fn check_standard_protocol_implementation(
        &mut self,
        class_name: &str,
        protocol: &str,
        interface_type: &TypeNode,
    ) {
        self.check_standard_protocol_base_implementation(
            class_name,
            protocol,
            interface_type,
            &HashMap::new(),
        );
    }

    fn check_standard_protocol_base_implementation(
        &mut self,
        class_name: &str,
        protocol: &str,
        interface_type: &TypeNode,
        substitutions: &HashMap<String, usize>,
    ) {
        let Some(operator_protocol) = crate::operator::OperatorProtocol::from_name(protocol) else {
            return;
        };
        let receiver = self.class_instance_type_id(class_name);
        let arguments = type_node_arguments(interface_type)
            .iter()
            .map(|argument| {
                self.static_type_for_annotation_inner(argument, substitutions, &mut HashSet::new())
            })
            .collect::<Option<Vec<_>>>();
        let Some(arguments) = arguments else {
            return;
        };
        let Some(signature) = self.std_protocol_signature_from_arguments(
            protocol,
            operator_protocol.method_name(),
            &arguments,
            receiver,
        ) else {
            return;
        };
        let method_name = operator_protocol.method_name();
        let Some(contract) =
            self.class_member_contract(class_name, method_name, &mut HashSet::new())
        else {
            self.diagnostics.push(Diagnostic::error_with_code(
                interface_type.span,
                "implements-member-missing",
                format!(
                    "class `{class_name}` does not implement required member `{protocol}.{method_name}`"
                ),
            ));
            return;
        };
        let ClassMemberContract::Method(methods) = contract else {
            self.diagnostics.push(Diagnostic::error_with_code(
                interface_type.span,
                "implements-member-type",
                format!(
                    "standard protocol member `{protocol}.{method_name}` must be implemented as a method"
                ),
            ));
            return;
        };
        let public_methods = methods
            .iter()
            .filter(|method| method.access.is_public())
            .collect::<Vec<_>>();
        if public_methods.is_empty() {
            self.diagnostics.push(Diagnostic::error_with_code(
                interface_type.span,
                "implements-member-not-public",
                format!(
                    "class `{class_name}` must implement `{protocol}.{method_name}` as a public method"
                ),
            ));
            return;
        }

        let mut unknown = false;
        for method in public_methods {
            match self.class_method_matches_standard_signature(method, &signature) {
                ContractCompatibility::Compatible => return,
                ContractCompatibility::Unknown => unknown = true,
                ContractCompatibility::Mismatch => {}
            }
        }
        if unknown {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            interface_type.span,
            "implements-member-type",
            format!(
                "class `{class_name}` method `{method_name}` is not compatible with standard protocol `{protocol}.{method_name}`"
            ),
        ));
    }

    fn class_instance_type_id(&mut self, class_name: &str) -> usize {
        let parameters = self
            .classes
            .get(class_name)
            .map(|info| info.type_parameters.clone())
            .unwrap_or_default();
        if parameters.is_empty() {
            return self.intern_type(StaticType::Class(class_name.to_owned()));
        }
        let unknown = self.intern_type(StaticType::Unknown);
        self.intern_type(StaticType::GenericClass {
            name: class_name.to_owned(),
            arguments: vec![unknown; parameters.len()],
        })
    }

    fn class_method_matches_standard_signature(
        &mut self,
        method: &CallableContract,
        signature: &StaticProtocolSignature,
    ) -> ContractCompatibility {
        let expected_count = signature.parameters.len();
        if required_callable_parameter_count(method) > expected_count {
            return ContractCompatibility::Mismatch;
        }
        if maximum_callable_parameter_count(method).is_some_and(|count| count < expected_count) {
            return ContractCompatibility::Mismatch;
        }

        let mut unknown = false;
        for (index, expected) in signature.parameters.iter().enumerate() {
            let Some(parameter) = method.parameters.get(index) else {
                unknown = true;
                continue;
            };
            let Some(type_node) = &parameter.type_node else {
                unknown = true;
                continue;
            };
            let Some(actual) = self.static_type_for_annotation(type_node) else {
                unknown = true;
                continue;
            };
            if !self.static_types_compatible(*expected, actual) {
                return ContractCompatibility::Mismatch;
            }
        }

        let Some(return_type) = method.return_type.as_ref() else {
            unknown = true;
            return if unknown {
                ContractCompatibility::Unknown
            } else {
                ContractCompatibility::Compatible
            };
        };
        let Some(actual_return) = self.static_type_for_annotation(return_type) else {
            return ContractCompatibility::Unknown;
        };
        if !self.static_types_compatible(signature.return_type, actual_return) {
            return ContractCompatibility::Mismatch;
        }
        if unknown {
            ContractCompatibility::Unknown
        } else {
            ContractCompatibility::Compatible
        }
    }

    fn interface_type_parts(&self, type_id: usize) -> Option<(String, Vec<usize>)> {
        match self.types.get(type_id)? {
            StaticType::Interface(name) => Some((name.clone(), Vec::new())),
            StaticType::GenericInterface { name, arguments } => {
                Some((name.clone(), arguments.clone()))
            }
            _ => None,
        }
    }

    fn inferred_named_type_arguments(
        &mut self,
        actual: usize,
        expected_name: &str,
    ) -> Option<Vec<usize>> {
        self.inferred_named_type_arguments_inner(actual, expected_name, &mut HashSet::new())
    }

    fn inferred_named_type_arguments_inner(
        &mut self,
        actual: usize,
        expected_name: &str,
        visited: &mut HashSet<String>,
    ) -> Option<Vec<usize>> {
        let (name, arguments) = match self.types.get(actual).cloned()? {
            StaticType::Class(name) | StaticType::Interface(name) => (name, Vec::new()),
            StaticType::GenericClass { name, arguments }
            | StaticType::GenericInterface { name, arguments } => (name, arguments),
            StaticType::Intersection(members) => {
                for member in members {
                    if let Some(arguments) =
                        self.inferred_named_type_arguments_inner(member, expected_name, visited)
                    {
                        return Some(arguments);
                    }
                }
                return None;
            }
            _ => return None,
        };
        if name == expected_name
            || self
                .canonical_type_name(&name)
                .is_some_and(|canonical| canonical == expected_name)
        {
            return Some(arguments);
        }
        let visit_key = format!("{name}<{arguments:?}>");
        if !visited.insert(visit_key) {
            return None;
        }

        if let Some(contract) = self.interfaces.get(&name).cloned() {
            let substitutions =
                self.type_parameter_substitutions(&contract.type_parameters, &arguments);
            for base in &contract.base_types {
                let Some(base_id) = self.static_type_for_annotation_inner(
                    base,
                    &substitutions,
                    &mut HashSet::new(),
                ) else {
                    continue;
                };
                if let Some(found) =
                    self.inferred_named_type_arguments_inner(base_id, expected_name, visited)
                {
                    return Some(found);
                }
            }
            return None;
        }

        let info = self.classes.get(&name).cloned()?;
        let substitutions = self.class_type_substitutions(&name, &arguments);
        for implemented in &info.implemented_interface_types {
            let Some(implemented_id) = self.static_type_for_annotation_inner(
                implemented,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            if let Some(found) =
                self.inferred_named_type_arguments_inner(implemented_id, expected_name, visited)
            {
                return Some(found);
            }
        }
        for base in &info.base_types {
            let Some(base_id) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            if let Some(found) =
                self.inferred_named_type_arguments_inner(base_id, expected_name, visited)
            {
                return Some(found);
            }
        }
        None
    }

    fn class_member_contract(
        &self,
        class_name: &str,
        member_name: &str,
        visited: &mut HashSet<String>,
    ) -> Option<ClassMemberContract> {
        self.class_member_contract_in_position(class_name, member_name, false, visited)
    }

    fn class_member_contract_in_position(
        &self,
        class_name: &str,
        member_name: &str,
        is_static: bool,
        visited: &mut HashSet<String>,
    ) -> Option<ClassMemberContract> {
        if !visited.insert(class_name.to_owned()) {
            return None;
        }
        let info = self.classes.get(class_name)?;
        let properties = if is_static {
            &info.static_properties
        } else {
            &info.instance_properties
        };
        let methods = if is_static {
            &info.static_methods
        } else {
            &info.instance_methods
        };
        if let Some(property) = properties.get(member_name) {
            return Some(ClassMemberContract::Property(Box::new(property.clone())));
        }
        if let Some(methods) = methods.get(member_name) {
            return Some(ClassMemberContract::Method(methods.clone()));
        }
        for base in &info.bases {
            if let Some(contract) =
                self.class_member_contract_in_position(base, member_name, is_static, visited)
            {
                return Some(contract);
            }
            if !self.classes.contains_key(base) {
                return None;
            }
        }
        None
    }

    fn resolve_type_parameter_substitutions(
        &mut self,
        parameters: &[TypeParameter],
        arguments: &[TypeNode],
        outer: &HashMap<String, usize>,
    ) -> HashMap<String, usize> {
        let mut substitutions = outer.clone();
        for (index, parameter) in parameters.iter().enumerate() {
            let argument = arguments.get(index).or(parameter.default.as_ref());
            let Some(argument) = argument else {
                continue;
            };
            let Some(type_id) = self.static_type_for_annotation_inner(
                argument,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            substitutions.insert(parameter.name.name.clone(), type_id);
        }
        substitutions
    }

    fn check_using_resource(&mut self, declaration: &UsingDeclarator, is_await: bool) {
        let initializer_type = self.static_type_for_expression(&declaration.initializer);
        let (support, type_name) = match initializer_type {
            Some(type_id) => (
                self.dispose_support_for_static_type(type_id, &mut HashSet::new()),
                Some(self.display_static_type(type_id)),
            ),
            None => (DisposeSupport::Unknown, None),
        };
        let (support, type_name) = if support == DisposeSupport::Unknown {
            match &declaration.type_node {
                Some(type_node) => {
                    let support = self.dispose_support_for_type_node(type_node);
                    (
                        support,
                        type_name.or_else(|| Some(type_node_label(type_node))),
                    )
                }
                None => (support, type_name),
            }
        } else {
            (support, type_name)
        };
        let invalid = match support {
            DisposeSupport::Sync => false,
            DisposeSupport::Async | DisposeSupport::Mixed => !is_await,
            DisposeSupport::Invalid => true,
            DisposeSupport::Unknown => false,
        };
        if !invalid {
            return;
        }
        let declaration_kind = if is_await { "await using" } else { "using" };
        let type_name = type_name.unwrap_or_else(|| "unknown".to_owned());
        let detail = match support {
            DisposeSupport::Async => "only supports an asynchronous `dispose()` result",
            DisposeSupport::Mixed => {
                "has a release result that is not statically known to be synchronous"
            }
            _ => "does not provide a compatible public `dispose()` method",
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            declaration.span,
            "using-resource-type",
            format!("{declaration_kind} resource type `{type_name}` {detail}"),
        ));
    }

    fn dispose_support_for_type_node(&mut self, type_node: &TypeNode) -> DisposeSupport {
        if let Some(type_id) = self.static_type_for_annotation(type_node) {
            return self.dispose_support_for_static_type(type_id, &mut HashSet::new());
        }
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                let canonical = self
                    .lookup_type_binding(&name.name)
                    .and_then(|binding| binding.canonical);
                if canonical.as_deref() == Some("Disposable") {
                    return self.dispose_support_for_standard_disposable_node(arguments);
                }
                if canonical.as_deref() == Some("Generator") {
                    return DisposeSupport::Sync;
                }
                if self.interfaces.contains_key(&name.name) {
                    return self.interface_dispose_support(&name.name, &[], &mut HashSet::new());
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                if let Some(canonical) = self.canonical_std_type_name(name) {
                    match canonical {
                        "Disposable" => {
                            return self.dispose_support_for_standard_disposable_node(arguments);
                        }
                        "Generator" => return DisposeSupport::Sync,
                        _ => {}
                    }
                }
            }
            TypeNodeKind::Parenthesized(inner) => {
                return self.dispose_support_for_type_node(inner);
            }
            _ => {}
        }
        DisposeSupport::Unknown
    }

    fn dispose_support_for_standard_disposable_node(
        &mut self,
        arguments: &[TypeNode],
    ) -> DisposeSupport {
        if arguments.is_empty() {
            return DisposeSupport::Mixed;
        }
        if arguments.len() != 1 {
            return DisposeSupport::Invalid;
        }
        let Some(result_type) = self.static_type_for_annotation(&arguments[0]) else {
            return DisposeSupport::Unknown;
        };
        self.dispose_support_for_result_type(result_type, &mut HashSet::new())
    }

    fn dispose_support_for_static_type(
        &mut self,
        type_id: usize,
        visited: &mut HashSet<String>,
    ) -> DisposeSupport {
        let Some(static_type) = self.types.get(type_id).cloned() else {
            return DisposeSupport::Unknown;
        };
        match static_type {
            StaticType::Unknown | StaticType::Never => DisposeSupport::Unknown,
            StaticType::Null | StaticType::Undefined => DisposeSupport::Sync,
            StaticType::Class(name) => self.class_dispose_support(&name, &[], visited),
            StaticType::GenericClass { name, arguments } => {
                self.class_dispose_support(&name, &arguments, visited)
            }
            StaticType::Interface(name) => self.interface_dispose_support(&name, &[], visited),
            StaticType::GenericInterface { name, arguments } => {
                self.interface_dispose_support(&name, &arguments, visited)
            }
            StaticType::Union(members) => {
                let mut support = DisposeSupport::Sync;
                for member in members {
                    support = Self::combine_dispose_support(
                        support,
                        self.dispose_support_for_static_type(member, visited),
                    );
                }
                support
            }
            StaticType::Intersection(members) => {
                let mut support = None;
                let mut unknown = false;
                for member in members {
                    let member_support = self.dispose_support_for_static_type(member, visited);
                    match member_support {
                        DisposeSupport::Sync | DisposeSupport::Async | DisposeSupport::Mixed => {
                            support = Some(match support {
                                Some(previous) => {
                                    Self::combine_dispose_support(previous, member_support)
                                }
                                None => member_support,
                            });
                        }
                        DisposeSupport::Unknown => unknown = true,
                        DisposeSupport::Invalid => {}
                    }
                }
                support.unwrap_or(if unknown {
                    DisposeSupport::Unknown
                } else {
                    DisposeSupport::Invalid
                })
            }
            StaticType::Void
            | StaticType::Object
            | StaticType::Function { .. }
            | StaticType::Tuple(_)
            | StaticType::ReadonlyTuple(_)
            | StaticType::Array(_)
            | StaticType::ReadonlyArray(_)
            | StaticType::Promise { .. }
            | StaticType::Boolean
            | StaticType::Number
            | StaticType::String
            | StaticType::BigInt
            | StaticType::Symbol
            | StaticType::Enum(_)
            | StaticType::GenericEnum { .. }
            | StaticType::Literal(_) => DisposeSupport::Invalid,
        }
    }

    fn class_dispose_support(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> DisposeSupport {
        let visit_key = format!(
            "class:{class_name}<{}>",
            arguments
                .iter()
                .filter_map(|argument| self.types.get(*argument))
                .map(|argument| self.static_type_key(argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(visit_key) {
            return DisposeSupport::Unknown;
        }
        let Some(info) = self.classes.get(class_name).cloned() else {
            return DisposeSupport::Unknown;
        };
        if !self.class_definitions.contains(class_name) && !self.interfaces.contains_key(class_name)
        {
            return DisposeSupport::Unknown;
        }
        let substitutions = self.class_type_substitutions(class_name, arguments);
        if let Some(methods) = info.instance_methods.get("dispose") {
            let access = info
                .instance_access
                .get("dispose")
                .copied()
                .unwrap_or(MemberAccess::Public);
            if !access.is_public() {
                return DisposeSupport::Invalid;
            }
            let mut support = DisposeSupport::Invalid;
            for method in methods {
                if !Self::callable_accepts_argument_count(method, 0) {
                    continue;
                }
                match self.dispose_support_for_contract(method, &substitutions) {
                    DisposeSupport::Sync => return DisposeSupport::Sync,
                    DisposeSupport::Async => support = DisposeSupport::Async,
                    DisposeSupport::Mixed => support = DisposeSupport::Mixed,
                    DisposeSupport::Unknown if support == DisposeSupport::Invalid => {
                        support = DisposeSupport::Unknown;
                    }
                    _ => {}
                }
            }
            return support;
        }

        let mut unknown = false;
        for base in &info.bases {
            let support = self.class_dispose_support(base, &[], visited);
            match support {
                DisposeSupport::Sync | DisposeSupport::Async | DisposeSupport::Mixed => {
                    return support;
                }
                DisposeSupport::Unknown => unknown = true,
                DisposeSupport::Invalid => {}
            }
        }
        if unknown {
            DisposeSupport::Unknown
        } else {
            DisposeSupport::Invalid
        }
    }

    fn interface_dispose_support(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> DisposeSupport {
        let visit_key = format!(
            "interface:{interface_name}<{}>",
            arguments
                .iter()
                .filter_map(|argument| self.types.get(*argument))
                .map(|argument| self.static_type_key(argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(visit_key) {
            return DisposeSupport::Unknown;
        }
        match self.std_interface_identity(interface_name) {
            Some("Disposable") => {
                if arguments.is_empty() {
                    return DisposeSupport::Mixed;
                }
                if arguments.len() != 1 {
                    return DisposeSupport::Invalid;
                }
                return self.dispose_support_for_result_type(arguments[0], &mut HashSet::new());
            }
            Some("Generator") => return DisposeSupport::Sync,
            Some(_) => return DisposeSupport::Invalid,
            _ => {}
        }
        let Some(contract) = self.interfaces.get(interface_name).cloned() else {
            return DisposeSupport::Unknown;
        };
        let substitutions = self.type_parameter_substitutions(&contract.type_parameters, arguments);
        if let Some(methods) = contract.methods.get("dispose") {
            let mut support = DisposeSupport::Invalid;
            for method in methods {
                if !method.access.is_public()
                    || method.optional
                    || !Self::callable_accepts_argument_count(method, 0)
                {
                    continue;
                }
                match self.dispose_support_for_contract(method, &substitutions) {
                    DisposeSupport::Sync => return DisposeSupport::Sync,
                    DisposeSupport::Async => support = DisposeSupport::Async,
                    DisposeSupport::Mixed => support = DisposeSupport::Mixed,
                    DisposeSupport::Unknown if support == DisposeSupport::Invalid => {
                        support = DisposeSupport::Unknown;
                    }
                    _ => {}
                }
            }
            return support;
        }
        let mut unknown = false;
        for base in &contract.base_types {
            let Some(base_type) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                unknown = true;
                continue;
            };
            let support = self.dispose_support_for_static_type(base_type, visited);
            match support {
                DisposeSupport::Sync | DisposeSupport::Async | DisposeSupport::Mixed => {
                    return support;
                }
                DisposeSupport::Unknown => unknown = true,
                DisposeSupport::Invalid => {}
            }
        }
        if unknown {
            DisposeSupport::Unknown
        } else {
            DisposeSupport::Invalid
        }
    }

    fn type_parameter_substitutions(
        &mut self,
        parameters: &[TypeParameter],
        arguments: &[usize],
    ) -> HashMap<String, usize> {
        let mut substitutions = HashMap::new();
        for (index, parameter) in parameters.iter().enumerate() {
            if let Some(argument) = arguments.get(index) {
                substitutions.insert(parameter.name.name.clone(), *argument);
                continue;
            }
            let Some(default) = &parameter.default else {
                continue;
            };
            if let Some(default_type) = self.static_type_for_annotation(default) {
                substitutions.insert(parameter.name.name.clone(), default_type);
            }
        }
        substitutions
    }

    fn std_interface_identity(&self, name: &str) -> Option<&'static str> {
        if self.interfaces.contains_key(name) {
            return None;
        }
        if let Some(canonical) = self.canonical_type_name(name) {
            if let Some(export) = stdlib::export_by_name(canonical) {
                if stdlib::is_interface_name(export.name) {
                    return Some(export.name);
                }
            }
        }
        match name {
            "Disposable" => Some("Disposable"),
            "Cloneable" => Some("Cloneable"),
            "Hashable" => Some("Hashable"),
            "Iterator" => Some("Iterator"),
            "Iterable" => Some("Iterable"),
            "Generator" => Some("Generator"),
            _ => None,
        }
    }

    fn dispose_support_for_contract(
        &mut self,
        contract: &CallableContract,
        substitutions: &HashMap<String, usize>,
    ) -> DisposeSupport {
        let Some(return_type) = &contract.return_type else {
            return DisposeSupport::Unknown;
        };
        let Some(type_id) =
            self.static_type_for_annotation_inner(return_type, substitutions, &mut HashSet::new())
        else {
            return DisposeSupport::Unknown;
        };
        self.dispose_support_for_result_type(type_id, &mut HashSet::new())
    }

    fn dispose_support_for_result_type(
        &mut self,
        type_id: usize,
        visited: &mut HashSet<usize>,
    ) -> DisposeSupport {
        if !visited.insert(type_id) {
            return DisposeSupport::Unknown;
        }
        match self.types.get(type_id).cloned() {
            Some(StaticType::Void | StaticType::Undefined) => DisposeSupport::Sync,
            Some(StaticType::Promise { value, .. }) => {
                if self.is_void_type(value) {
                    DisposeSupport::Async
                } else if matches!(
                    self.types.get(value),
                    Some(StaticType::Unknown | StaticType::Never)
                ) {
                    DisposeSupport::Unknown
                } else {
                    DisposeSupport::Invalid
                }
            }
            Some(StaticType::Union(members)) => {
                let mut support = DisposeSupport::Sync;
                for member in members {
                    support = Self::combine_dispose_support(
                        support,
                        self.dispose_support_for_result_type(member, visited),
                    );
                }
                support
            }
            Some(StaticType::Unknown | StaticType::Never) => DisposeSupport::Unknown,
            Some(_) => DisposeSupport::Invalid,
            None => DisposeSupport::Unknown,
        }
    }

    fn using_release_error_type(&mut self, declaration: &UsingDeclarator) -> Option<usize> {
        let annotation_type = declaration
            .type_node
            .as_ref()
            .and_then(|type_node| self.static_type_for_annotation(type_node));
        let mut errors = Vec::new();
        for type_id in annotation_type
            .into_iter()
            .chain(self.static_type_for_expression(&declaration.initializer))
        {
            errors.extend(self.dispose_errors_for_static_type(type_id, &mut HashSet::new()));
        }
        self.union_non_never_types(errors)
    }

    fn dispose_errors_for_static_type(
        &mut self,
        type_id: usize,
        visited: &mut HashSet<String>,
    ) -> Vec<usize> {
        let Some(static_type) = self.types.get(type_id).cloned() else {
            return Vec::new();
        };
        match static_type {
            StaticType::Null | StaticType::Undefined | StaticType::Unknown | StaticType::Never => {
                Vec::new()
            }
            StaticType::Class(name) => self.class_dispose_errors(&name, &[], visited),
            StaticType::GenericClass { name, arguments } => {
                self.class_dispose_errors(&name, &arguments, visited)
            }
            StaticType::Interface(name) => self.interface_dispose_errors(&name, &[], visited),
            StaticType::GenericInterface { name, arguments } => {
                self.interface_dispose_errors(&name, &arguments, visited)
            }
            StaticType::Union(members) | StaticType::Intersection(members) => {
                let mut errors = Vec::new();
                for member in members {
                    errors.extend(self.dispose_errors_for_static_type(member, visited));
                }
                errors
            }
            StaticType::Void
            | StaticType::Object
            | StaticType::Function { .. }
            | StaticType::Tuple(_)
            | StaticType::ReadonlyTuple(_)
            | StaticType::Array(_)
            | StaticType::ReadonlyArray(_)
            | StaticType::Promise { .. }
            | StaticType::Boolean
            | StaticType::Number
            | StaticType::String
            | StaticType::BigInt
            | StaticType::Symbol
            | StaticType::Enum(_)
            | StaticType::GenericEnum { .. }
            | StaticType::Literal(_) => Vec::new(),
        }
    }

    fn class_dispose_errors(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Vec<usize> {
        let visit_key = format!(
            "dispose-errors:class:{class_name}<{}>",
            arguments
                .iter()
                .filter_map(|argument| self.types.get(*argument))
                .map(|argument| self.static_type_key(argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(visit_key) {
            return Vec::new();
        }
        let Some(info) = self.classes.get(class_name).cloned() else {
            return Vec::new();
        };
        if !self.class_definitions.contains(class_name) && !self.interfaces.contains_key(class_name)
        {
            return Vec::new();
        }
        let substitutions = self.class_type_substitutions(class_name, arguments);
        if let Some(methods) = info.instance_methods.get("dispose") {
            let access = info
                .instance_access
                .get("dispose")
                .copied()
                .unwrap_or(MemberAccess::Public);
            if !access.is_public() {
                return Vec::new();
            }
            let mut errors = Vec::new();
            for method in methods {
                if Self::callable_accepts_argument_count(method, 0) {
                    errors.extend(self.dispose_errors_for_contract(method, &substitutions));
                }
            }
            return errors;
        }
        let mut errors = Vec::new();
        for base in &info.bases {
            errors.extend(self.class_dispose_errors(base, &[], visited));
        }
        errors
    }

    fn interface_dispose_errors(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Vec<usize> {
        let visit_key = format!(
            "dispose-errors:interface:{interface_name}<{}>",
            arguments
                .iter()
                .filter_map(|argument| self.types.get(*argument))
                .map(|argument| self.static_type_key(argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(visit_key) {
            return Vec::new();
        }
        match self.std_interface_identity(interface_name) {
            Some("Disposable") => {
                let Some(result_type) = arguments.first().copied() else {
                    return Vec::new();
                };
                return self.dispose_errors_for_result_type(result_type);
            }
            Some("Generator") => return Vec::new(),
            Some(_) => return Vec::new(),
            _ => {}
        }
        let Some(contract) = self.interfaces.get(interface_name).cloned() else {
            return Vec::new();
        };
        let substitutions = self.type_parameter_substitutions(&contract.type_parameters, arguments);
        if let Some(methods) = contract.methods.get("dispose") {
            let mut errors = Vec::new();
            for method in methods {
                if method.access.is_public()
                    && !method.optional
                    && Self::callable_accepts_argument_count(method, 0)
                {
                    errors.extend(self.dispose_errors_for_contract(method, &substitutions));
                }
            }
            return errors;
        }
        let mut errors = Vec::new();
        for base in &contract.base_types {
            let Some(base_type) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            errors.extend(self.dispose_errors_for_static_type(base_type, visited));
        }
        errors
    }

    fn dispose_errors_for_contract(
        &mut self,
        contract: &CallableContract,
        substitutions: &HashMap<String, usize>,
    ) -> Vec<usize> {
        let Some(return_type) = &contract.return_type else {
            return Vec::new();
        };
        let Some(type_id) =
            self.static_type_for_annotation_inner(return_type, substitutions, &mut HashSet::new())
        else {
            return Vec::new();
        };
        self.dispose_errors_for_result_type(type_id)
    }

    fn dispose_errors_for_result_type(&mut self, type_id: usize) -> Vec<usize> {
        match self.types.get(type_id).cloned() {
            Some(StaticType::Promise { error, .. }) => {
                if matches!(self.types.get(error), Some(StaticType::Never)) {
                    Vec::new()
                } else {
                    vec![error]
                }
            }
            Some(StaticType::Union(members)) => {
                let mut errors = Vec::new();
                for member in members {
                    errors.extend(self.dispose_errors_for_result_type(member));
                }
                errors
            }
            _ => Vec::new(),
        }
    }

    fn union_non_never_types(&mut self, types: Vec<usize>) -> Option<usize> {
        let mut seen = HashSet::new();
        let types = types
            .into_iter()
            .filter(|type_id| {
                seen.insert(*type_id)
                    && !matches!(self.types.get(*type_id), Some(StaticType::Never))
            })
            .collect::<Vec<_>>();
        (!types.is_empty()).then(|| self.intern_union(types))
    }

    fn is_void_type(&self, type_id: usize) -> bool {
        match self.types.get(type_id) {
            Some(StaticType::Void | StaticType::Undefined) => true,
            Some(StaticType::Union(members)) => {
                members.iter().all(|member| self.is_void_type(*member))
            }
            _ => false,
        }
    }

    fn combine_dispose_support(left: DisposeSupport, right: DisposeSupport) -> DisposeSupport {
        match (left, right) {
            (DisposeSupport::Invalid, _) | (_, DisposeSupport::Invalid) => DisposeSupport::Invalid,
            (DisposeSupport::Unknown, _) | (_, DisposeSupport::Unknown) => DisposeSupport::Unknown,
            (DisposeSupport::Mixed, _) | (_, DisposeSupport::Mixed) => DisposeSupport::Mixed,
            (DisposeSupport::Sync, DisposeSupport::Sync) => DisposeSupport::Sync,
            (DisposeSupport::Async, DisposeSupport::Async) => DisposeSupport::Async,
            (DisposeSupport::Sync, DisposeSupport::Async)
            | (DisposeSupport::Async, DisposeSupport::Sync) => DisposeSupport::Mixed,
        }
    }

    fn check_interface_property_contract(
        &mut self,
        class_name: &str,
        interface_name: &str,
        member_name: &str,
        interface_property: &PropertyContract,
        class_property: &PropertyContract,
        substitutions: &HashMap<String, usize>,
    ) {
        if !interface_property.readonly && class_property.readonly {
            self.diagnostics.push(Diagnostic::error_with_code(
                class_property.span,
                "implements-member-type",
                format!(
                    "class `{class_name}` member `{member_name}` must be mutable to satisfy mutable interface member `{interface_name}.{member_name}`"
                ),
            ));
            return;
        }

        let Some(interface_type) = interface_property.type_node.as_ref() else {
            return;
        };
        let Some(interface_type) = self.static_type_for_annotation_inner(
            interface_type,
            substitutions,
            &mut HashSet::new(),
        ) else {
            return;
        };
        let class_type = match &class_property.type_node {
            Some(type_node) => self.static_type_for_annotation(type_node),
            None => class_property
                .initializer
                .as_ref()
                .and_then(|initializer| self.static_type_for_expression(initializer)),
        };
        let Some(class_type) = class_type else {
            return;
        };
        let compatible = if interface_property.readonly {
            self.static_types_compatible(interface_type, class_type)
        } else {
            self.static_types_compatible(interface_type, class_type)
                && self.static_types_compatible(class_type, interface_type)
        };
        if compatible {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            class_property.span,
            "implements-member-type",
            format!(
                "class `{class_name}` member `{member_name}` has type `{}`, which is not compatible with interface `{interface_name}.{member_name}` type `{}`",
                self.display_static_type(class_type),
                self.display_static_type(interface_type)
            ),
        ));
    }

    fn interface_method_compatibility(
        &mut self,
        interface_method: &CallableContract,
        class_methods: &[CallableContract],
        substitutions: &HashMap<String, usize>,
    ) -> ContractCompatibility {
        let mut saw_unknown = false;
        for class_method in class_methods {
            match self.callable_contract_compatibility(
                interface_method,
                class_method,
                substitutions,
            ) {
                ContractCompatibility::Compatible => return ContractCompatibility::Compatible,
                ContractCompatibility::Unknown => saw_unknown = true,
                ContractCompatibility::Mismatch => {}
            }
        }
        if saw_unknown {
            ContractCompatibility::Unknown
        } else {
            ContractCompatibility::Mismatch
        }
    }

    fn callable_contract_compatibility(
        &mut self,
        interface_method: &CallableContract,
        class_method: &CallableContract,
        substitutions: &HashMap<String, usize>,
    ) -> ContractCompatibility {
        let interface_minimum = required_callable_parameter_count(interface_method);
        let interface_maximum = maximum_callable_parameter_count(interface_method);
        let class_minimum = required_callable_parameter_count(class_method);
        let class_maximum = maximum_callable_parameter_count(class_method);
        if class_minimum > interface_minimum {
            return ContractCompatibility::Mismatch;
        }
        match (interface_maximum, class_maximum) {
            (Some(interface_maximum), Some(class_maximum)) if class_maximum < interface_maximum => {
                return ContractCompatibility::Mismatch;
            }
            (None, Some(_)) => return ContractCompatibility::Mismatch,
            _ => {}
        }

        let mut unknown = false;
        let parameter_count = interface_method
            .parameters
            .len()
            .max(class_method.parameters.len());
        for index in 0..parameter_count {
            let interface_parameter = interface_method.parameters.get(index);
            let class_parameter = class_method.parameters.get(index);
            let (Some(interface_parameter), Some(class_parameter)) =
                (interface_parameter, class_parameter)
            else {
                unknown = true;
                continue;
            };
            let Some(interface_type) = &interface_parameter.type_node else {
                unknown = true;
                continue;
            };
            let Some(class_type) = &class_parameter.type_node else {
                unknown = true;
                continue;
            };
            let Some(interface_type) = self.static_type_for_annotation_inner(
                interface_type,
                substitutions,
                &mut HashSet::new(),
            ) else {
                unknown = true;
                continue;
            };
            let Some(class_type) = self.static_type_for_annotation(class_type) else {
                unknown = true;
                continue;
            };
            if !self.static_types_compatible(class_type, interface_type) {
                return ContractCompatibility::Mismatch;
            }
        }

        match (
            interface_method.return_type.as_ref(),
            class_method.return_type.as_ref(),
        ) {
            (Some(interface_return), Some(class_return)) => {
                let Some(interface_return) = self.static_type_for_annotation_inner(
                    interface_return,
                    substitutions,
                    &mut HashSet::new(),
                ) else {
                    return ContractCompatibility::Unknown;
                };
                let Some(class_return) = self.static_type_for_annotation(class_return) else {
                    return ContractCompatibility::Unknown;
                };
                if !self.static_types_compatible(interface_return, class_return) {
                    return ContractCompatibility::Mismatch;
                }
            }
            (None, None) => {}
            _ => unknown = true,
        }

        if unknown {
            ContractCompatibility::Unknown
        } else {
            ContractCompatibility::Compatible
        }
    }

    fn is_readonly_field(&self, class_name: &str, field: &str, is_static: bool) -> bool {
        let mut pending = vec![class_name];
        let mut visited = HashSet::new();
        while let Some(class_name) = pending.pop() {
            if !visited.insert(class_name) {
                continue;
            }
            let Some(info) = self.classes.get(class_name) else {
                continue;
            };
            let readonly = if is_static {
                &info.static_readonly_fields
            } else {
                &info.readonly_fields
            };
            if readonly.contains(field) {
                return true;
            }
            pending.extend(info.bases.iter().map(String::as_str));
        }
        false
    }

    fn find_member(
        &self,
        class_name: &str,
        member: &str,
        prefer_static: bool,
    ) -> Option<(String, bool, MemberAccess)> {
        self.find_member_with_position(class_name, member, prefer_static)
            .or_else(|| self.find_member_with_position(class_name, member, !prefer_static))
    }

    fn find_member_with_position(
        &self,
        class_name: &str,
        member: &str,
        is_static: bool,
    ) -> Option<(String, bool, MemberAccess)> {
        let mut pending = vec![class_name.to_owned()];
        let mut visited = HashSet::new();
        while let Some(class_name) = pending.pop() {
            if !visited.insert(class_name.clone()) {
                continue;
            }
            let Some(info) = self.classes.get(&class_name) else {
                continue;
            };
            let access = if is_static {
                info.static_access.get(member)
            } else {
                info.instance_access.get(member)
            };
            if let Some(access) = access {
                return Some((class_name, is_static, *access));
            }
            pending.extend(info.bases.iter().cloned());
        }
        None
    }

    fn class_derives_from(&self, class_name: &str, base: &str) -> bool {
        let mut pending = vec![class_name.to_owned()];
        let mut visited = HashSet::new();
        while let Some(class_name) = pending.pop() {
            if class_name == base {
                return true;
            }
            if !visited.insert(class_name.clone()) {
                continue;
            }
            let Some(info) = self.classes.get(&class_name) else {
                continue;
            };
            pending.extend(info.bases.iter().cloned());
        }
        false
    }

    fn class_implements(&self, class_name: &str, interface_name: &str) -> bool {
        let mut pending = vec![class_name.to_owned()];
        let mut visited = HashSet::new();
        while let Some(class_name) = pending.pop() {
            if !visited.insert(class_name.clone()) {
                continue;
            }
            let Some(info) = self.classes.get(&class_name) else {
                continue;
            };
            if info.implemented_interfaces.iter().any(|implemented| {
                self.canonical_type_name(implemented).unwrap_or(implemented)
                    == self
                        .canonical_type_name(interface_name)
                        .unwrap_or(interface_name)
            }) {
                return true;
            }
            pending.extend(info.bases.iter().cloned());
        }
        false
    }

    fn interface_derives_from(&self, interface_name: &str, base: &str) -> bool {
        let mut pending = vec![interface_name.to_owned()];
        let mut visited = HashSet::new();
        while let Some(interface_name) = pending.pop() {
            if interface_name == base {
                return true;
            }
            if !visited.insert(interface_name.clone()) {
                continue;
            }
            let Some(contract) = self.interfaces.get(&interface_name) else {
                continue;
            };
            pending.extend(contract.bases.iter().cloned());
        }
        false
    }

    fn named_type_satisfies_static_type(
        &self,
        name: &str,
        argument_shapes: &[String],
        expected_id: usize,
        visited: &mut HashSet<String>,
    ) -> bool {
        let current_shape = if argument_shapes.is_empty() {
            name.to_owned()
        } else {
            format!("{name}<{}>", argument_shapes.join(","))
        };
        if current_shape == self.static_type_shape_key(expected_id) {
            return true;
        }
        let canonical = self.canonical_type_name(name).unwrap_or(name);
        if !visited.insert(format!("{canonical}<{}>", argument_shapes.join(","))) {
            return false;
        }

        if let Some(contract) = self.interfaces.get(name).or_else(|| {
            (canonical != name)
                .then(|| self.interfaces.get(canonical))
                .flatten()
        }) {
            let substitutions = contract
                .type_parameters
                .iter()
                .zip(argument_shapes)
                .map(|(parameter, shape)| (parameter.name.name.clone(), shape.clone()))
                .collect::<HashMap<_, _>>();
            if contract.base_types.iter().any(|base| {
                self.type_node_satisfies_static_type(base, &substitutions, expected_id, visited)
            }) {
                return true;
            }
        }

        let Some(info) = self.classes.get(name).or_else(|| {
            (canonical != name)
                .then(|| self.classes.get(canonical))
                .flatten()
        }) else {
            return false;
        };
        let argument_shapes = (0..info.type_parameters.len())
            .map(|index| argument_shapes.get(index).cloned().unwrap_or_default())
            .collect::<Vec<_>>();
        let substitutions = info
            .type_parameters
            .iter()
            .zip(&argument_shapes)
            .map(|(parameter, shape)| (parameter.name.name.clone(), shape.clone()))
            .collect::<HashMap<_, _>>();
        info.base_types.iter().any(|base| {
            self.type_node_satisfies_static_type(base, &substitutions, expected_id, visited)
        }) || info.implemented_interface_types.iter().any(|implemented| {
            self.type_node_satisfies_static_type(implemented, &substitutions, expected_id, visited)
        })
    }

    fn type_node_satisfies_static_type(
        &self,
        type_node: &TypeNode,
        substitutions: &HashMap<String, String>,
        expected_id: usize,
        visited: &mut HashSet<String>,
    ) -> bool {
        if self.type_node_shape_key(type_node, substitutions)
            == self.static_type_shape_key(expected_id)
        {
            return true;
        }
        if let Some(constraints) = self.expanded_transparent_constraints(type_node) {
            return constraints.iter().any(|constraint| {
                self.type_node_satisfies_static_type(
                    constraint,
                    &HashMap::new(),
                    expected_id,
                    visited,
                )
            });
        }
        let Some(name) = self.canonical_type_node_name(type_node) else {
            return false;
        };
        let argument_shapes = type_node_arguments(type_node)
            .iter()
            .map(|argument| self.type_node_shape_key(argument, substitutions))
            .collect::<Vec<_>>();
        self.named_type_satisfies_static_type(&name, &argument_shapes, expected_id, visited)
    }

    fn type_node_shape_key(
        &self,
        type_node: &TypeNode,
        substitutions: &HashMap<String, String>,
    ) -> String {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if arguments.is_empty() {
                    if let Some(substituted) = substitutions.get(&name.name) {
                        return substituted.clone();
                    }
                }
                let name = self.canonical_type_name(&name.name).unwrap_or(&name.name);
                if arguments.is_empty() {
                    name.to_owned()
                } else {
                    format!(
                        "{name}<{}>",
                        arguments
                            .iter()
                            .map(|argument| self.type_node_shape_key(argument, substitutions))
                            .collect::<Vec<_>>()
                            .join(",")
                    )
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let name = self
                    .canonical_std_type_name(name)
                    .map(str::to_owned)
                    .unwrap_or_else(|| entity_name_key(name));
                if arguments.is_empty() {
                    name
                } else {
                    format!(
                        "{name}<{}>",
                        arguments
                            .iter()
                            .map(|argument| self.type_node_shape_key(argument, substitutions))
                            .collect::<Vec<_>>()
                            .join(",")
                    )
                }
            }
            TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Optional(inner) => {
                self.type_node_shape_key(inner, substitutions)
            }
            TypeNodeKind::Readonly(inner) => {
                format!(
                    "readonly {}",
                    self.type_node_shape_key(inner, substitutions)
                )
            }
            TypeNodeKind::Array(inner) => {
                format!("Array<{}>", self.type_node_shape_key(inner, substitutions))
            }
            TypeNodeKind::Tuple(elements) => format!(
                "[{}]",
                elements
                    .iter()
                    .map(|element| self.type_node_shape_key(element, substitutions))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            TypeNodeKind::Literal(literal) => static_literal_from_type_literal(literal)
                .map_or_else(
                    || type_key(type_node),
                    |literal| self.static_type_key(&literal),
                ),
            _ => type_key(type_node),
        }
    }

    fn static_type_shape_key(&self, type_id: usize) -> String {
        let Some(static_type) = self.types.get(type_id) else {
            return "?".to_owned();
        };
        match static_type {
            StaticType::Unknown => "unknown".to_owned(),
            StaticType::Never => "never".to_owned(),
            StaticType::Void => "void".to_owned(),
            StaticType::Object => "Object".to_owned(),
            StaticType::Number => "Number".to_owned(),
            StaticType::String => "String".to_owned(),
            StaticType::Boolean => "Boolean".to_owned(),
            StaticType::BigInt => "BigInt".to_owned(),
            StaticType::Symbol => "Symbol".to_owned(),
            StaticType::Null => "null".to_owned(),
            StaticType::Undefined => "undefined".to_owned(),
            StaticType::Literal(literal) => literal.key(),
            StaticType::Class(name) | StaticType::Interface(name) => name.clone(),
            StaticType::GenericClass { name, arguments }
            | StaticType::GenericInterface { name, arguments } => format!(
                "{name}<{}>",
                arguments
                    .iter()
                    .map(|argument| self.static_type_shape_key(*argument))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::Array(element) => {
                format!("Array<{}>", self.static_type_shape_key(*element))
            }
            StaticType::ReadonlyArray(element) => {
                format!("ReadonlyArray<{}>", self.static_type_shape_key(*element))
            }
            StaticType::Tuple(elements) => format!(
                "[{}]",
                elements
                    .iter()
                    .map(|element| self.static_type_shape_key(*element))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::ReadonlyTuple(elements) => format!(
                "readonly [{}]",
                elements
                    .iter()
                    .map(|element| self.static_type_shape_key(*element))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::Promise { value, error } => format!(
                "Promise<{},{}>",
                self.static_type_shape_key(*value),
                self.static_type_shape_key(*error)
            ),
            StaticType::Enum(name) | StaticType::GenericEnum { name, .. } => name.clone(),
            StaticType::Function { .. } | StaticType::Intersection(_) | StaticType::Union(_) => {
                self.static_type_key(static_type)
            }
        }
    }

    fn known_receiver(&mut self, expression: &Expression) -> Option<KnownReceiver> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                let binding = self.lookup(&identifier.name)?;
                if binding.kind == BindingKind::Class {
                    Some(KnownReceiver {
                        class_name: identifier.name.clone(),
                        class_arguments: Vec::new(),
                        is_static: true,
                        instance_class: None,
                    })
                } else {
                    self.receiver_from_static_type(binding.type_id?)
                }
            }
            ExpressionKind::This | ExpressionKind::Super => {
                let context = self.class_context()?;
                Some(KnownReceiver {
                    class_name: context.name.clone(),
                    class_arguments: Vec::new(),
                    is_static: context.is_static,
                    instance_class: (!context.is_static).then(|| context.name.clone()),
                })
            }
            ExpressionKind::New { callee, .. } | ExpressionKind::Call { callee, .. } => {
                let identifier = direct_identifier(callee)?;
                if !self.classes.contains_key(&identifier.name) {
                    return self
                        .static_type_for_expression(expression)
                        .and_then(|type_id| self.receiver_from_static_type(type_id));
                }
                self.static_type_for_expression(expression)
                    .and_then(|type_id| self.receiver_from_static_type(type_id))
                    .or_else(|| {
                        Some(KnownReceiver {
                            class_name: identifier.name.clone(),
                            class_arguments: Vec::new(),
                            is_static: false,
                            instance_class: Some(identifier.name.clone()),
                        })
                    })
            }
            ExpressionKind::Parenthesized(inner) => self.known_receiver(inner),
            ExpressionKind::As { type_node, .. } => self
                .static_type_for_annotation(type_node)
                .and_then(|type_id| self.receiver_from_static_type(type_id)),
            _ => None,
        }
    }

    fn receiver_from_static_type(&self, type_id: usize) -> Option<KnownReceiver> {
        if let Some(class_name) = builtin_member_receiver_name(self.types.get(type_id)?) {
            return Some(KnownReceiver {
                class_name: class_name.to_owned(),
                class_arguments: Vec::new(),
                is_static: false,
                instance_class: Some(class_name.to_owned()),
            });
        }
        match self.types.get(type_id)? {
            StaticType::Function { signatures } => Some(KnownReceiver {
                class_name: signatures.first()?.constructor_owner.clone()?,
                class_arguments: Vec::new(),
                is_static: true,
                instance_class: None,
            }),
            StaticType::Class(name) => Some(KnownReceiver {
                class_name: name.clone(),
                class_arguments: Vec::new(),
                is_static: false,
                instance_class: Some(name.clone()),
            }),
            StaticType::GenericClass { name, arguments } => Some(KnownReceiver {
                class_name: name.clone(),
                class_arguments: arguments.clone(),
                is_static: false,
                instance_class: Some(name.clone()),
            }),
            StaticType::Interface(name) => Some(KnownReceiver {
                class_name: name.clone(),
                class_arguments: Vec::new(),
                is_static: self
                    .interfaces
                    .get(name)
                    .is_some_and(|contract| !contract.construct_signatures.is_empty()),
                instance_class: None,
            }),
            StaticType::GenericInterface { name, arguments } => Some(KnownReceiver {
                class_name: name.clone(),
                class_arguments: arguments.clone(),
                is_static: self
                    .interfaces
                    .get(name)
                    .is_some_and(|contract| !contract.construct_signatures.is_empty()),
                instance_class: None,
            }),
            _ => None,
        }
    }

    fn check_member_access(&mut self, object: &Expression, member: &str, span: Span) {
        if let ExpressionKind::Parenthesized(inner) = &object.kind {
            self.check_member_access(inner, member, span);
            return;
        }
        let resolved = self.known_receiver(object).and_then(|receiver| {
            self.find_member(&receiver.class_name, member, receiver.is_static)
                .map(|entry| (receiver, entry))
        });
        let Some((receiver, (owner, member_is_static, access))) = resolved else {
            if let ExpressionKind::As { expression, .. } = &object.kind {
                self.check_member_access(expression, member, span);
            }
            return;
        };

        if receiver.is_static && !member_is_static {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "instance-member-on-class",
                format!(
                    "instance member `{}` cannot be accessed on the class constructor `{}`",
                    display_member_name(&owner, member),
                    receiver.class_name
                ),
            ));
            return;
        }
        if !receiver.is_static && member_is_static {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "static-member-on-instance",
                format!(
                    "static member `{}` must be accessed on the class constructor `{}`",
                    display_member_name(&owner, member),
                    receiver.class_name
                ),
            ));
            return;
        }

        let current = self.class_context().map(|context| context.name.clone());
        match access {
            MemberAccess::Public => {}
            MemberAccess::Private => {
                if current.as_deref() != Some(owner.as_str()) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "private-member-access",
                        format!(
                            "private member `{}` is only accessible inside class `{owner}`",
                            display_member_name(&owner, member)
                        ),
                    ));
                }
            }
            MemberAccess::Protected => {
                let Some(current) = current else {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "protected-member-access",
                        format!(
                            "protected member `{}` is only accessible inside class `{owner}` or its subclasses",
                            display_member_name(&owner, member)
                        ),
                    ));
                    return;
                };
                if !self.class_derives_from(&current, &owner) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "protected-member-access",
                        format!(
                            "protected member `{}` is only accessible inside class `{owner}` or its subclasses",
                            display_member_name(&owner, member)
                        ),
                    ));
                    return;
                }
                if let Some(instance_class) = &receiver.instance_class {
                    if !self.class_derives_from(instance_class, &current) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            span,
                            "protected-member-access",
                            format!(
                                "protected member `{}` cannot be accessed through an instance of `{instance_class}` inside class `{current}`",
                                display_member_name(&owner, member)
                            ),
                        ));
                    }
                }
            }
        }
    }

    fn check_constructor_access(&mut self, class_name: &str, is_super: bool, span: Span) {
        let Some(info) = self.classes.get(class_name) else {
            return;
        };
        let is_abstract = info.is_abstract;
        let access = info.constructor_access.unwrap_or(MemberAccess::Public);
        if is_abstract && !is_super {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "abstract-class-instantiation",
                format!("cannot instantiate abstract class `{class_name}`"),
            ));
            return;
        }
        if access == MemberAccess::Public {
            return;
        }

        let current = self.class_context().map(|context| context.name.clone());
        let allowed = if is_super {
            access == MemberAccess::Protected
                && current
                    .as_deref()
                    .is_some_and(|current| self.class_derives_from(current, class_name))
        } else {
            current.as_deref() == Some(class_name)
        };
        if allowed {
            return;
        }
        let label = match access {
            MemberAccess::Private => "private",
            MemberAccess::Protected => "protected",
            MemberAccess::Public => return,
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "inaccessible-constructor",
            format!("{label} constructor of class `{class_name}` is not accessible here"),
        ));
    }

    fn check_super_constructor_access(&mut self, span: Span) {
        let Some(context) = self.class_context() else {
            return;
        };
        let Some(info) = self.classes.get(&context.name) else {
            return;
        };
        let Some(base) = info.bases.first() else {
            return;
        };
        if !context.is_constructor || context.is_static {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "super-call-outside-constructor",
                "`super()` is only allowed inside the constructor of a derived class",
            ));
            return;
        }
        let base = base.clone();
        self.check_constructor_access(&base, true, span);
    }

    fn match_domain(&mut self, subject: &Expression) -> Option<MatchDomain> {
        let type_id = self.static_type_for_expression(subject)?;
        self.match_domain_for_static_type(type_id, false)
    }

    fn match_domain_for_static_type(
        &self,
        type_id: usize,
        open_unsupported: bool,
    ) -> Option<MatchDomain> {
        let Some(static_type) = self.types.get(type_id) else {
            return Some(MatchDomain::Open {
                label: self.display_static_type(type_id),
            });
        };
        if open_unsupported
            && matches!(
                static_type,
                StaticType::Tuple(_) | StaticType::ReadonlyTuple(_)
            )
        {
            return Some(MatchDomain::Open {
                label: self.display_static_type(type_id),
            });
        }
        match static_type {
            StaticType::Never => Some(MatchDomain::Empty),
            StaticType::Boolean => Some(MatchDomain::Boolean),
            StaticType::Literal(StaticLiteral::Boolean(_)) => Some(MatchDomain::Boolean),
            StaticType::Enum(name) | StaticType::GenericEnum { name, .. } => {
                let canonical = self
                    .canonical_enum_type_name(name)
                    .unwrap_or_else(|| name.clone());
                self.enums.get(&canonical).map_or_else(
                    || {
                        open_unsupported.then(|| MatchDomain::Open {
                            label: self.display_static_type(type_id),
                        })
                    },
                    |info| {
                        Some(MatchDomain::Enum {
                            name: canonical,
                            members: info.members.clone(),
                        })
                    },
                )
            }
            StaticType::Union(members) => {
                let mut domain = Some(MatchDomain::Empty);
                for member in members {
                    let member_domain =
                        self.match_domain_for_static_type(*member, open_unsupported);
                    let member_domain = member_domain?;
                    domain = match (domain.expect("union domain exists"), member_domain) {
                        (MatchDomain::Empty, next) | (next, MatchDomain::Empty) => Some(next),
                        (MatchDomain::Boolean, MatchDomain::Boolean) => Some(MatchDomain::Boolean),
                        (
                            MatchDomain::Enum {
                                name: left_name,
                                members: mut left_members,
                            },
                            MatchDomain::Enum {
                                name: right_name,
                                members: right_members,
                            },
                        ) if left_name == right_name => {
                            left_members.extend(right_members);
                            Some(MatchDomain::Enum {
                                name: left_name,
                                members: left_members,
                            })
                        }
                        _ => {
                            return Some(MatchDomain::Open {
                                label: self.display_static_type(type_id),
                            });
                        }
                    };
                }
                domain
            }
            StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements) => {
                let mut element_domains = Vec::with_capacity(elements.len());
                for element in elements {
                    element_domains.push(
                        self.match_domain_for_static_type(*element, open_unsupported)
                            .unwrap_or_else(|| MatchDomain::Open {
                                label: self.display_static_type(*element),
                            }),
                    );
                }
                if element_domains
                    .iter()
                    .all(|domain| matches!(domain, MatchDomain::Open { .. }))
                {
                    return Some(MatchDomain::Tuple {
                        label: self.display_static_type(type_id),
                        elements: element_domains,
                    });
                }
                if element_domains
                    .iter()
                    .any(|domain| structured_match_domain_size(domain).is_none_or(|size| size == 0))
                {
                    return Some(MatchDomain::Empty);
                }
                let Some(size) = element_domains.iter().try_fold(1usize, |total, domain| {
                    total.checked_mul(structured_match_domain_size(domain)?)
                }) else {
                    return Some(MatchDomain::Open {
                        label: self.display_static_type(type_id),
                    });
                };
                if size > 256 {
                    return Some(MatchDomain::Open {
                        label: self.display_static_type(type_id),
                    });
                }
                Some(MatchDomain::Tuple {
                    label: self.display_static_type(type_id),
                    elements: element_domains,
                })
            }
            _ => Some(MatchDomain::Open {
                label: self.display_static_type(type_id),
            }),
        }
    }

    fn check_match_exhaustiveness(&mut self, match_expression: &MatchExpression) {
        let Some(domain) = self.match_domain(&match_expression.subject) else {
            return;
        };
        let open_domain_with_catch_all = matches!(&domain, MatchDomain::Open { .. })
            && match_expression
                .arms
                .iter()
                .any(|arm| arm.guard.is_none() && pattern_is_irrefutable(&arm.pattern));
        let mut covered = HashSet::new();
        let mut payload_missing = HashMap::new();
        let mut catch_all = matches!(&domain, MatchDomain::Tuple { elements, .. }
            if elements.iter().any(|element| matches!(element, MatchDomain::Open { .. })));
        let mut uncertain = false;
        for arm in &match_expression.arms {
            if arm.guard.is_some() {
                continue;
            }
            collect_runtime_pattern_coverage(
                &arm.pattern,
                &domain,
                &mut covered,
                &mut catch_all,
                &mut uncertain,
            );
        }
        if let MatchDomain::Enum { name, members } = &domain {
            let members = members.clone();
            let name = name.clone();
            for member in members {
                if covered.contains(&member) {
                    continue;
                }
                if let Some(missing) =
                    self.missing_enum_payload_labels(&match_expression.arms, &name, &member)
                {
                    if missing.is_empty() {
                        covered.insert(member);
                    } else {
                        payload_missing.insert(member, missing);
                    }
                }
            }
        }
        if matches!(domain, MatchDomain::Tuple { .. }) {
            if let Some(missing) = self.missing_tuple_combinations(&match_expression.arms, &domain)
            {
                payload_missing.insert("tuple".to_owned(), missing);
            }
        }
        self.report_missing_match_members(
            &domain,
            &covered,
            &payload_missing,
            catch_all || open_domain_with_catch_all,
            uncertain,
            match_expression.span,
        );
    }

    fn check_type_match_exhaustiveness(&mut self, match_expression: &TypeMatchExpression) {
        let (domain, subject_type) =
            match self.static_type_for_annotation(&match_expression.subject) {
                Some(subject_type) => (
                    self.match_domain_for_static_type(subject_type, true)
                        .expect("type-level match domains are always checkable"),
                    subject_type,
                ),
                None => (
                    MatchDomain::Open {
                        label: type_node_label(&match_expression.subject),
                    },
                    usize::MAX,
                ),
            };
        self.check_type_match_exhaustiveness_for_domain(match_expression, domain, subject_type);
    }

    fn check_type_match_exhaustiveness_for_domain(
        &mut self,
        match_expression: &TypeMatchExpression,
        domain: MatchDomain,
        subject_type: usize,
    ) {
        if !self.reported_type_match_instances.insert((
            match_expression.span.start,
            match_expression.span.end,
            subject_type,
        )) {
            return;
        }
        let mut covered = HashSet::new();
        let mut catch_all = false;
        let mut uncertain = false;
        for arm in &match_expression.arms {
            if arm.guard.is_some() {
                continue;
            }
            collect_type_pattern_coverage(
                &arm.pattern,
                &domain,
                &mut covered,
                &mut catch_all,
                &mut uncertain,
            );
        }
        self.report_missing_match_members(
            &domain,
            &covered,
            &HashMap::new(),
            catch_all,
            uncertain,
            match_expression.span,
        );
    }

    fn missing_enum_payload_labels(
        &self,
        arms: &[MatchArm],
        enum_name: &str,
        member: &str,
    ) -> Option<Vec<String>> {
        let info = self.enums.get(enum_name)?;
        let fields = info.payload_fields.get(member)?;
        if fields.is_empty() {
            return Some(Vec::new());
        }
        let domains = fields
            .iter()
            .map(|field| self.payload_domain(field))
            .collect::<Option<Vec<_>>>()?;
        let combinations = payload_combinations(&domains);
        if combinations.len() > 256 {
            return None;
        }
        let mut signatures = Vec::new();
        for arm in arms {
            if arm.guard.is_some() {
                continue;
            }
            collect_enum_payload_signatures(&arm.pattern, enum_name, member, &mut signatures);
        }
        combinations
            .into_iter()
            .filter(|combination| {
                !signatures.iter().any(|signature| {
                    signature.len() == combination.len()
                        && signature
                            .iter()
                            .zip(combination)
                            .all(|(signature, value)| signature == "*" || signature == value)
                })
            })
            .map(|combination| combination.join(", "))
            .collect::<Vec<_>>()
            .into()
    }

    fn payload_domain(&self, type_node: &TypeNode) -> Option<PayloadDomain> {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } if name.name == "Boolean" => {
                Some(PayloadDomain::Boolean)
            }
            TypeNodeKind::Named { name, .. } if self.enums.contains_key(&name.name) => {
                Some(PayloadDomain::Enum {
                    members: self.enums.get(&name.name)?.members.clone(),
                })
            }
            TypeNodeKind::Tuple(elements) => {
                let mut domains = Vec::with_capacity(elements.len());
                for element in elements {
                    domains.push(self.payload_domain(element)?);
                }
                Some(PayloadDomain::Tuple(domains))
            }
            TypeNodeKind::Parenthesized(inner) => self.payload_domain(inner),
            _ => None,
        }
    }

    fn missing_tuple_combinations(
        &self,
        arms: &[MatchArm],
        domain: &MatchDomain,
    ) -> Option<Vec<String>> {
        let combinations = match_domain_combinations(domain)?;
        if combinations.len() > 256 {
            return None;
        }
        let mut signatures = Vec::new();
        for arm in arms {
            if arm.guard.is_some() {
                continue;
            }
            signatures.extend(pattern_combinations(&arm.pattern)?);
        }
        combinations
            .into_iter()
            .filter(|combination| {
                !signatures.iter().any(|signature| {
                    signature.len() == combination.len()
                        && signature
                            .iter()
                            .zip(combination)
                            .all(|(signature, value)| signature == "*" || signature == value)
                })
            })
            .map(|combination| combination.join(", "))
            .collect::<Vec<_>>()
            .into()
    }

    fn report_missing_match_members(
        &mut self,
        domain: &MatchDomain,
        covered: &HashSet<String>,
        payload_missing: &HashMap<String, Vec<String>>,
        catch_all: bool,
        uncertain: bool,
        span: Span,
    ) {
        if catch_all
            || (uncertain
                && !matches!(domain, MatchDomain::Open { .. } | MatchDomain::Tuple { .. }))
        {
            return;
        }
        let (prefix, missing) = match domain {
            MatchDomain::Empty => return,
            MatchDomain::Boolean => {
                let mut missing = Vec::new();
                if !covered.contains("true") {
                    missing.push("true".to_owned());
                }
                if !covered.contains("false") {
                    missing.push("false".to_owned());
                }
                ("", missing)
            }
            MatchDomain::Enum { name, members } => {
                let missing = members
                    .iter()
                    .filter(|member| !covered.contains(member.as_str()))
                    .map(|member| {
                        payload_missing.get(member).map_or_else(
                            || member.clone(),
                            |values| {
                                if values.is_empty() {
                                    member.clone()
                                } else {
                                    format!("{member}({})", values.join(" | "))
                                }
                            },
                        )
                    })
                    .collect::<Vec<_>>();
                (name.as_str(), missing)
            }
            MatchDomain::Tuple { label, .. } => {
                let mut missing = Vec::new();
                if let Some(values) = payload_missing.get("tuple") {
                    missing.extend(values.iter().cloned());
                }
                (label.as_str(), missing)
            }
            MatchDomain::Open { label } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "non-exhaustive-match",
                    format!(
                        "match over open type `{label}` is not exhaustive; add an unguarded catch-all arm"
                    ),
                ));
                return;
            }
        };
        if missing.is_empty() {
            return;
        }
        let mut missing = missing;
        missing.sort();
        let missing = missing
            .into_iter()
            .map(|member| {
                if prefix.is_empty() {
                    format!("`{member}`")
                } else {
                    format!("`{prefix}.{member}`")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "non-exhaustive-match",
            format!("match is not exhaustive; missing {missing}"),
        ));
    }

    fn override_target(&self, class_name: &str, member: &str, is_static: bool) -> OverrideLookup {
        let Some(info) = self.classes.get(class_name) else {
            return OverrideLookup::Unknown;
        };
        if info.bases.is_empty() {
            return OverrideLookup::NotFound;
        }

        let mut pending = info.bases.clone();
        let mut visited = HashSet::new();
        let mut saw_known_base = false;
        let mut unknown_member = false;
        let mut wrong_static = false;
        while let Some(base) = pending.pop() {
            if !visited.insert(base.clone()) {
                continue;
            }
            let Some(base_info) = self.classes.get(&base) else {
                continue;
            };
            saw_known_base = true;
            let same = if is_static {
                &base_info.static_members
            } else {
                &base_info.instance_members
            };
            let opposite = if is_static {
                &base_info.instance_members
            } else {
                &base_info.static_members
            };
            if same.contains(member) {
                let Some(contract) = self.declared_class_member_contract(&base, member, is_static)
                else {
                    unknown_member = true;
                    pending.extend(base_info.bases.iter().cloned());
                    continue;
                };
                let access = if is_static {
                    base_info.static_access.get(member)
                } else {
                    base_info.instance_access.get(member)
                }
                .copied()
                .unwrap_or(MemberAccess::Public);
                return OverrideLookup::Found(OverrideMember {
                    owner: base,
                    contract,
                    access,
                });
            }
            if opposite.contains(member) {
                wrong_static = true;
            }
            pending.extend(base_info.bases.iter().cloned());
        }

        if unknown_member {
            OverrideLookup::Unknown
        } else if wrong_static {
            OverrideLookup::StaticMismatch
        } else if saw_known_base {
            OverrideLookup::NotFound
        } else {
            OverrideLookup::Unknown
        }
    }

    fn check_member_overrides(&mut self, class_name: &str, members: &[ClassMember]) {
        let mut checked = HashSet::new();
        for member in members {
            let (name, is_static, access) = match &member.kind {
                ClassMemberKind::Field(field) if field.modifiers.is_override => (
                    member_name_key(&field.name),
                    field.modifiers.is_static,
                    MemberAccess::from_modifier(field.modifiers.access),
                ),
                ClassMemberKind::Method(method) if method.modifiers.is_override => (
                    member_name_key(&method.name),
                    method.modifiers.is_static,
                    MemberAccess::from_modifier(method.modifiers.access),
                ),
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor)
                    if accessor.modifiers.is_override =>
                {
                    (
                        member_name_key(&accessor.name),
                        accessor.modifiers.is_static,
                        MemberAccess::from_modifier(accessor.modifiers.access),
                    )
                }
                _ => continue,
            };
            let Some(name) = name else {
                continue;
            };
            if !checked.insert((name.clone(), is_static)) {
                continue;
            }
            match self.override_target(class_name, &name, is_static) {
                OverrideLookup::Unknown => {}
                OverrideLookup::Found(target) => {
                    let member_label = display_member_name(class_name, &name);
                    let base_label = display_member_name(&target.owner, &name);
                    if Self::access_is_tighter(target.access, access) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            member.span,
                            "override-access-tightened",
                            format!(
                                "`override` member `{member_label}` cannot use stricter access than base member `{base_label}`"
                            ),
                        ));
                        continue;
                    }
                    let Some(current) =
                        self.declared_class_member_contract(class_name, &name, is_static)
                    else {
                        continue;
                    };
                    match (target.contract, current) {
                        (
                            ClassMemberContract::Property(base_property),
                            ClassMemberContract::Property(current_property),
                        ) => {
                            self.check_override_property_contract(
                                &member_label,
                                member.span,
                                &base_property,
                                &current_property,
                                &base_label,
                            );
                        }
                        (
                            ClassMemberContract::Method(base_methods),
                            ClassMemberContract::Method(current_methods),
                        ) => {
                            match self
                                .override_method_contract_status(&base_methods, &current_methods)
                            {
                                OverrideContractStatus::Compatible
                                | OverrideContractStatus::Unknown => {}
                                OverrideContractStatus::GenericMismatch => {
                                    self.diagnostics.push(Diagnostic::error_with_code(
                                        member.span,
                                        "override-generic-signature",
                                        format!(
                                            "`override` method `{member_label}` has generic parameters incompatible with base method `{base_label}`"
                                        ),
                                    ));
                                }
                                OverrideContractStatus::SignatureMismatch => {
                                    self.diagnostics.push(Diagnostic::error_with_code(
                                        member.span,
                                        "override-method-signature",
                                        format!(
                                            "`override` method `{member_label}` is not compatible with base method `{base_label}`"
                                        ),
                                    ));
                                }
                            }
                        }
                        (base_contract, current_contract) => {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                member.span,
                                "override-member-kind",
                                format!(
                                    "`override` member `{member_label}` is a {}, but base member `{base_label}` is a {}",
                                    Self::class_member_contract_kind(&current_contract),
                                    Self::class_member_contract_kind(&base_contract)
                                ),
                            ));
                        }
                    }
                }
                OverrideLookup::NotFound => {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        member.span,
                        "override-member-not-found",
                        format!(
                            "`override` member `{}` does not exist on a base class",
                            display_member_name(class_name, &name)
                        ),
                    ));
                }
                OverrideLookup::StaticMismatch => {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        member.span,
                        "override-static-mismatch",
                        format!(
                            "`override` member `{}` must use the same static or instance placement as its base member",
                            display_member_name(class_name, &name)
                        ),
                    ));
                }
            }
        }
    }

    fn declared_class_member_contract(
        &self,
        class_name: &str,
        member: &str,
        is_static: bool,
    ) -> Option<ClassMemberContract> {
        let info = self.classes.get(class_name)?;
        let properties = if is_static {
            &info.static_properties
        } else {
            &info.instance_properties
        };
        if let Some(property) = properties.get(member) {
            return Some(ClassMemberContract::Property(Box::new(property.clone())));
        }
        let methods = if is_static {
            &info.static_methods
        } else {
            &info.instance_methods
        };
        methods
            .get(member)
            .cloned()
            .map(ClassMemberContract::Method)
    }

    fn access_is_tighter(base: MemberAccess, current: MemberAccess) -> bool {
        match base {
            MemberAccess::Public => !current.is_public(),
            MemberAccess::Protected => current == MemberAccess::Private,
            MemberAccess::Private => false,
        }
    }

    fn class_member_contract_kind(contract: &ClassMemberContract) -> &'static str {
        match contract {
            ClassMemberContract::Property(_) => "property",
            ClassMemberContract::Method(_) => "method",
        }
    }

    fn check_override_property_contract(
        &mut self,
        member_label: &str,
        span: Span,
        base_property: &PropertyContract,
        current_property: &PropertyContract,
        base_label: &str,
    ) {
        if !base_property.optional && current_property.optional {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "override-property-optionality",
                format!(
                    "`override` member `{member_label}` cannot make required base member `{base_label}` optional"
                ),
            ));
            return;
        }
        if !base_property.readonly && current_property.readonly {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "override-property-readonly",
                format!(
                    "`override` member `{member_label}` cannot add `readonly` to mutable base member `{base_label}`"
                ),
            ));
            return;
        }

        let Some(base_type) = self.property_contract_static_type(base_property) else {
            return;
        };
        let Some(current_type) = self.property_contract_static_type(current_property) else {
            return;
        };
        if self.static_types_compatible(base_type, current_type) {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "override-property-type",
            format!(
                "`override` member `{member_label}` has type `{}`, which is not compatible with base member `{base_label}` type `{}`",
                self.display_static_type(current_type),
                self.display_static_type(base_type)
            ),
        ));
    }

    fn property_contract_static_type(&mut self, property: &PropertyContract) -> Option<usize> {
        if let Some(type_node) = &property.type_node {
            return self.static_type_for_annotation(type_node);
        }
        property
            .initializer
            .as_ref()
            .and_then(|initializer| self.static_type_for_expression(initializer))
    }

    fn override_method_contract_status(
        &mut self,
        base_methods: &[CallableContract],
        current_methods: &[CallableContract],
    ) -> OverrideContractStatus {
        let mut any_base = false;
        let mut generic_unknown = false;
        let mut signature_unknown = false;
        for base_method in base_methods {
            any_base = true;
            let mut generic_compatible = false;
            let mut base_generic_unknown = false;
            for current_method in current_methods {
                match self.generic_contract_compatibility(base_method, current_method) {
                    ContractCompatibility::Compatible => generic_compatible = true,
                    ContractCompatibility::Unknown => base_generic_unknown = true,
                    ContractCompatibility::Mismatch => {}
                }
            }
            if !generic_compatible {
                if base_generic_unknown {
                    generic_unknown = true;
                    continue;
                }
                return OverrideContractStatus::GenericMismatch;
            }

            let mut signature_compatible = false;
            let mut base_signature_unknown = false;
            for current_method in current_methods {
                if self.generic_contract_compatibility(base_method, current_method)
                    == ContractCompatibility::Mismatch
                {
                    continue;
                }
                match self.callable_contract_compatibility(
                    base_method,
                    current_method,
                    &HashMap::new(),
                ) {
                    ContractCompatibility::Compatible => signature_compatible = true,
                    ContractCompatibility::Unknown => base_signature_unknown = true,
                    ContractCompatibility::Mismatch => {}
                }
            }
            if !signature_compatible {
                if base_signature_unknown {
                    signature_unknown = true;
                } else {
                    return OverrideContractStatus::SignatureMismatch;
                }
            }
        }

        if !any_base || generic_unknown || signature_unknown {
            OverrideContractStatus::Unknown
        } else {
            OverrideContractStatus::Compatible
        }
    }

    fn generic_contract_compatibility(
        &mut self,
        base: &CallableContract,
        current: &CallableContract,
    ) -> ContractCompatibility {
        if base.type_parameters.len() != current.type_parameters.len() {
            return ContractCompatibility::Mismatch;
        }
        let mut unknown = false;
        for (base_parameter, current_parameter) in
            base.type_parameters.iter().zip(&current.type_parameters)
        {
            match (&base_parameter.constraint, &current_parameter.constraint) {
                (None, None) => {}
                (None, Some(_)) => return ContractCompatibility::Mismatch,
                (Some(_), None) => {}
                (Some(base_constraint), Some(current_constraint)) => {
                    let base_type = self.static_type_for_annotation(base_constraint);
                    let current_type = self.static_type_for_annotation(current_constraint);
                    match (base_type, current_type) {
                        (Some(base_type), Some(current_type))
                            if !self.static_types_compatible(current_type, base_type) =>
                        {
                            return ContractCompatibility::Mismatch;
                        }
                        (Some(_), Some(_)) => {}
                        _ => {
                            if alpha_normalized_type_key_for_parameters(
                                base_constraint,
                                &base.type_parameters,
                            ) != alpha_normalized_type_key_for_parameters(
                                current_constraint,
                                &current.type_parameters,
                            ) {
                                unknown = true;
                            }
                        }
                    }
                }
            }

            match (&base_parameter.default, &current_parameter.default) {
                (None, _) => {}
                (Some(_), None) => return ContractCompatibility::Mismatch,
                (Some(base_default), Some(current_default)) => {
                    let base_type = self.static_type_for_annotation(base_default);
                    let current_type = self.static_type_for_annotation(current_default);
                    let compatible = match (base_type, current_type) {
                        (Some(base_type), Some(current_type)) => {
                            self.static_types_compatible(base_type, current_type)
                                && self.static_types_compatible(current_type, base_type)
                        }
                        _ => {
                            alpha_normalized_type_key_for_parameters(
                                base_default,
                                &base.type_parameters,
                            ) == alpha_normalized_type_key_for_parameters(
                                current_default,
                                &current.type_parameters,
                            )
                        }
                    };
                    if !compatible {
                        unknown = true;
                    }
                }
            }
        }
        if unknown {
            ContractCompatibility::Unknown
        } else {
            ContractCompatibility::Compatible
        }
    }

    fn intern_type(&mut self, static_type: StaticType) -> usize {
        let static_type = self.normalize_static_type(static_type);
        if let Some(index) = self.types.iter().position(|candidate| {
            self.static_type_key(candidate) == self.static_type_key(&static_type)
        }) {
            return index;
        }
        let index = self.types.len();
        self.types.push(static_type);
        index
    }

    fn intern_union(&mut self, members: impl IntoIterator<Item = usize>) -> usize {
        let members = members.into_iter().collect::<Vec<_>>();
        self.intern_type(StaticType::Union(members))
    }

    fn intern_intersection(&mut self, members: impl IntoIterator<Item = usize>) -> usize {
        let mut flattened = Vec::new();
        let mut pending = members.into_iter().collect::<Vec<_>>();
        let mut seen = HashSet::new();
        while let Some(member) = pending.pop() {
            match self.types.get(member).cloned() {
                Some(StaticType::Unknown) => {}
                Some(StaticType::Never) => {
                    return self.intern_type(StaticType::Never);
                }
                Some(StaticType::Intersection(nested)) => pending.extend(nested),
                Some(static_type) => {
                    let key = self.static_type_key(&static_type);
                    if seen.insert(key) {
                        flattened.push(member);
                    }
                }
                None => {}
            }
        }
        if flattened.iter().any(|left| {
            flattened
                .iter()
                .any(|right| left != right && self.intersection_conflicts(*left, *right))
        }) {
            return self.intern_type(StaticType::Never);
        }
        let mut redundant = vec![false; flattened.len()];
        for (index, member) in flattened.iter().copied().enumerate() {
            for (other_index, other) in flattened.iter().copied().enumerate() {
                if index == other_index {
                    continue;
                }
                if self.static_types_compatible(member, other)
                    && !self.static_types_compatible(other, member)
                {
                    redundant[index] = true;
                    break;
                }
            }
        }
        let mut flattened = flattened
            .into_iter()
            .enumerate()
            .filter_map(|(index, member)| (!redundant[index]).then_some(member))
            .collect::<Vec<_>>();
        match flattened.as_slice() {
            [] => self.intern_type(StaticType::Unknown),
            [only] => *only,
            _ => {
                flattened.sort_by_key(|member| {
                    self.types
                        .get(*member)
                        .map_or_else(String::new, |member| self.static_type_key(member))
                });
                self.intern_type(StaticType::Intersection(flattened))
            }
        }
    }

    fn intersection_conflicts(&mut self, left_id: usize, right_id: usize) -> bool {
        let (Some(left), Some(right)) = (
            self.types.get(left_id).cloned(),
            self.types.get(right_id).cloned(),
        ) else {
            return false;
        };
        if self.interface_property_conflicts(&left, &right) {
            return true;
        }
        let primitive = |static_type: &StaticType| {
            matches!(
                static_type,
                StaticType::Number
                    | StaticType::String
                    | StaticType::Boolean
                    | StaticType::BigInt
                    | StaticType::Symbol
                    | StaticType::Null
                    | StaticType::Undefined
                    | StaticType::Literal(_)
            )
        };
        if primitive(&left) && primitive(&right) {
            return !self.static_types_compatible(left_id, right_id)
                && !self.static_types_compatible(right_id, left_id);
        }
        match (left, right) {
            (StaticType::Class(left), StaticType::Class(right))
            | (
                StaticType::GenericClass { name: left, .. },
                StaticType::GenericClass { name: right, .. },
            )
            | (StaticType::Class(left), StaticType::GenericClass { name: right, .. })
            | (StaticType::GenericClass { name: left, .. }, StaticType::Class(right)) => {
                !self.class_derives_from(&left, &right) && !self.class_derives_from(&right, &left)
            }
            _ => false,
        }
    }

    fn interface_property_conflicts(&mut self, left: &StaticType, right: &StaticType) -> bool {
        let Some((left_contract, left_substitutions)) = self.interface_contract_instance(left)
        else {
            return false;
        };
        let Some((right_contract, right_substitutions)) = self.interface_contract_instance(right)
        else {
            return false;
        };
        for (member, left_property) in &left_contract.properties {
            let Some(right_property) = right_contract.properties.get(member) else {
                continue;
            };
            let (Some(left_type), Some(right_type)) = (
                left_property.type_node.as_ref(),
                right_property.type_node.as_ref(),
            ) else {
                continue;
            };
            let Some(left_type) = self.static_type_for_annotation_inner(
                left_type,
                &left_substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            let Some(right_type) = self.static_type_for_annotation_inner(
                right_type,
                &right_substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            let left_accepts_right = self.static_types_compatible(left_type, right_type);
            let right_accepts_left = self.static_types_compatible(right_type, left_type);
            let conflict = if left_property.readonly && right_property.readonly {
                !left_accepts_right && !right_accepts_left
            } else {
                !left_accepts_right || !right_accepts_left
            };
            if conflict {
                return true;
            }
        }
        false
    }

    fn interface_contract_instance(
        &self,
        static_type: &StaticType,
    ) -> Option<(InterfaceContract, HashMap<String, usize>)> {
        let (name, arguments) = match static_type {
            StaticType::Interface(name) => (name, &[][..]),
            StaticType::GenericInterface { name, arguments } => (name, arguments.as_slice()),
            _ => return None,
        };
        let contract = self.interfaces.get(name)?.clone();
        let substitutions = contract
            .type_parameters
            .iter()
            .zip(arguments)
            .map(|(parameter, argument)| (parameter.name.name.clone(), *argument))
            .collect();
        Some((contract, substitutions))
    }

    fn interface_function_signatures(
        &mut self,
        type_id: usize,
    ) -> Option<Vec<StaticFunctionSignature>> {
        let static_type = self.types.get(type_id)?.clone();
        let (contract, substitutions) = self.interface_contract_instance(&static_type)?;
        let signatures = if contract.call_signatures.is_empty() {
            contract.construct_signatures
        } else {
            contract.call_signatures
        };
        if signatures.is_empty() {
            return None;
        }
        Some(
            signatures
                .iter()
                .map(|signature| {
                    self.static_function_signature_for_contract_with_substitutions(
                        signature,
                        &substitutions,
                    )
                })
                .collect(),
        )
    }

    fn interface_call_return_type(
        &mut self,
        type_id: usize,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
    ) -> Option<usize> {
        let static_type = self.types.get(type_id)?.clone();
        let (contract, base_substitutions) = self.interface_contract_instance(&static_type)?;
        let contracts = if contract.call_signatures.is_empty() {
            &contract.construct_signatures
        } else {
            &contract.call_signatures
        };
        if contracts.is_empty() {
            return None;
        }
        self.generic_call_return(
            contracts,
            type_arguments,
            arguments,
            trailing_closure,
            &base_substitutions,
        )
    }

    fn interface_construct_signatures(
        &mut self,
        type_id: usize,
    ) -> Option<Vec<StaticFunctionSignature>> {
        let static_type = self.types.get(type_id)?.clone();
        let (contract, substitutions) = self.interface_contract_instance(&static_type)?;
        if contract.construct_signatures.is_empty() {
            return None;
        }
        Some(
            contract
                .construct_signatures
                .iter()
                .map(|signature| {
                    self.static_function_signature_for_contract_with_substitutions(
                        signature,
                        &substitutions,
                    )
                })
                .collect(),
        )
    }

    fn interface_accepts_function_signatures(
        &self,
        expected_id: usize,
        actual_signatures: &[StaticFunctionSignature],
    ) -> bool {
        let Some(expected) = self.types.get(expected_id) else {
            return false;
        };
        let Some((contract, substitutions)) = self.interface_contract_instance(expected) else {
            return false;
        };
        let is_construct = actual_signatures
            .first()
            .is_some_and(|signature| signature.is_construct);
        let expected_signatures = if is_construct {
            &contract.construct_signatures
        } else {
            &contract.call_signatures
        };
        if expected_signatures.is_empty() {
            return false;
        }
        let shape_substitutions = contract
            .type_parameters
            .iter()
            .filter_map(|parameter| {
                substitutions.get(&parameter.name.name).map(|argument| {
                    (
                        parameter.name.name.clone(),
                        self.static_type_shape_key(*argument),
                    )
                })
            })
            .collect::<HashMap<_, _>>();
        expected_signatures.iter().all(|expected_signature| {
            actual_signatures.iter().any(|actual_signature| {
                self.contract_accepts_static_signature(
                    expected_signature,
                    &shape_substitutions,
                    actual_signature,
                )
            })
        })
    }

    fn interface_accepts_function_contracts(
        &mut self,
        expected_id: usize,
        actual_contracts: &[CallableContract],
    ) -> bool {
        let Some(expected) = self.types.get(expected_id).cloned() else {
            return false;
        };
        let Some((contract, substitutions)) = self.interface_contract_instance(&expected) else {
            return false;
        };
        let is_construct = actual_contracts
            .first()
            .is_some_and(|contract| contract.is_construct);
        let expected_signatures = if is_construct {
            &contract.construct_signatures
        } else {
            &contract.call_signatures
        };
        if expected_signatures.is_empty() {
            return false;
        }
        expected_signatures.iter().all(|expected_signature| {
            actual_contracts.iter().any(|actual_contract| {
                self.callable_contract_assignable(
                    expected_signature,
                    &substitutions,
                    actual_contract,
                )
            })
        })
    }

    fn callable_contract_assignable(
        &mut self,
        expected: &CallableContract,
        expected_substitutions: &HashMap<String, usize>,
        actual: &CallableContract,
    ) -> bool {
        if expected.is_construct != actual.is_construct {
            return false;
        }
        let expected_minimum = required_callable_parameter_count(expected);
        let actual_minimum = required_callable_parameter_count(actual);
        if actual_minimum > expected_minimum {
            return false;
        }
        let expected_maximum = maximum_callable_parameter_count(expected);
        let actual_maximum = maximum_callable_parameter_count(actual);
        match (expected_maximum, actual_maximum) {
            (Some(expected_maximum), Some(actual_maximum)) if actual_maximum < expected_maximum => {
                return false;
            }
            (None, Some(_)) => return false,
            _ => {}
        }

        let parameter_count = expected.parameters.len().max(actual.parameters.len());
        for index in 0..parameter_count {
            let expected_parameter = expected.parameters.get(index).or_else(|| {
                expected
                    .parameters
                    .last()
                    .filter(|parameter| parameter.is_rest)
            });
            let actual_parameter = actual.parameters.get(index).or_else(|| {
                actual
                    .parameters
                    .last()
                    .filter(|parameter| parameter.is_rest)
            });
            let (Some(expected_parameter), Some(actual_parameter)) =
                (expected_parameter, actual_parameter)
            else {
                if matches!(expected_parameter, Some(parameter) if parameter.optional) {
                    continue;
                }
                return false;
            };
            let (Some(expected_type), Some(actual_type)) = (
                expected_parameter.type_node.as_ref(),
                actual_parameter.type_node.as_ref(),
            ) else {
                continue;
            };
            let expected_alpha =
                alpha_normalized_type_key_for_parameters(expected_type, &expected.type_parameters);
            let actual_alpha =
                alpha_normalized_type_key_for_parameters(actual_type, &actual.type_parameters);
            if expected_alpha == actual_alpha {
                continue;
            }
            let expected_type = self.static_type_for_annotation_inner(
                expected_type,
                expected_substitutions,
                &mut HashSet::new(),
            );
            let actual_type = self.static_type_for_annotation(actual_type);
            let compatible = match (expected_type, actual_type) {
                (Some(expected_type), Some(actual_type)) => {
                    self.static_types_compatible(actual_type, expected_type)
                }
                _ => false,
            };
            if !compatible {
                return false;
            }
        }

        let (Some(expected_return), Some(actual_return)) =
            (expected.return_type.as_ref(), actual.return_type.as_ref())
        else {
            return expected.return_type.is_none() && actual.return_type.is_none();
        };
        let expected_alpha =
            alpha_normalized_type_key_for_parameters(expected_return, &expected.type_parameters);
        let actual_alpha =
            alpha_normalized_type_key_for_parameters(actual_return, &actual.type_parameters);
        if expected_alpha == actual_alpha {
            return true;
        }
        let expected_return = self.static_type_for_annotation_inner(
            expected_return,
            expected_substitutions,
            &mut HashSet::new(),
        );
        let actual_return = self.static_type_for_annotation(actual_return);
        match (expected_return, actual_return) {
            (Some(expected_return), Some(actual_return)) => {
                matches!(
                    self.types.get(expected_return),
                    Some(StaticType::Void | StaticType::Undefined)
                ) || self.static_types_compatible(expected_return, actual_return)
            }
            _ => false,
        }
    }

    fn contract_accepts_static_signature(
        &self,
        expected: &CallableContract,
        substitutions: &HashMap<String, String>,
        actual: &StaticFunctionSignature,
    ) -> bool {
        if expected.is_construct != actual.is_construct {
            return false;
        }
        let expected_minimum = expected
            .parameters
            .iter()
            .take_while(|parameter| !parameter.optional && !parameter.is_rest)
            .count();
        let actual_minimum = actual
            .parameters
            .iter()
            .take_while(|parameter| !parameter.optional && !parameter.is_rest)
            .count();
        if actual_minimum > expected_minimum {
            return false;
        }
        let expected_maximum = if expected
            .parameters
            .last()
            .is_some_and(|parameter| parameter.is_rest)
        {
            None
        } else {
            Some(expected.parameters.len())
        };
        let actual_maximum = static_function_maximum_arity(actual);
        match (expected_maximum, actual_maximum) {
            (Some(expected), Some(actual)) if actual < expected => return false,
            (Some(_), None) => {}
            (None, Some(_)) => return false,
            _ => {}
        }

        for (index, expected_parameter) in expected.parameters.iter().enumerate() {
            let actual_parameter = actual.parameters.get(index).or_else(|| {
                actual
                    .parameters
                    .last()
                    .filter(|parameter| parameter.is_rest)
            });
            let Some(actual_parameter) = actual_parameter else {
                if expected_parameter.optional {
                    continue;
                }
                return false;
            };
            let Some(expected_type) = expected_parameter.type_node.as_ref() else {
                continue;
            };
            let expected_shape = self.type_node_shape_key(expected_type, substitutions);
            let actual_shape = self.static_type_shape_key(actual_parameter.type_id);
            if expected_shape != actual_shape
                && !matches!(
                    self.types.get(actual_parameter.type_id),
                    Some(StaticType::Unknown)
                )
            {
                return false;
            }
        }

        let Some(expected_return) = expected.return_type.as_ref() else {
            return false;
        };
        let expected_shape = self.type_node_shape_key(expected_return, substitutions);
        let actual_shape = self.static_type_shape_key(actual.return_type);
        expected_shape == actual_shape
            || matches!(self.types.get(actual.return_type), Some(StaticType::Never))
    }

    fn non_nullish_type(&mut self, type_id: usize) -> Option<usize> {
        let static_type = self.types.get(type_id).cloned()?;
        match static_type {
            StaticType::Null | StaticType::Undefined => Some(self.intern_type(StaticType::Never)),
            StaticType::Union(members) => {
                let remaining = members
                    .into_iter()
                    .filter(|member| {
                        !matches!(
                            self.types.get(*member),
                            Some(StaticType::Null | StaticType::Undefined)
                        )
                    })
                    .collect::<Vec<_>>();
                Some(self.intern_union(remaining))
            }
            _ => Some(type_id),
        }
    }

    fn normalize_static_type(&self, static_type: StaticType) -> StaticType {
        let StaticType::Union(members) = static_type else {
            return static_type;
        };
        let mut flattened = Vec::<usize>::new();
        let mut seen = HashSet::new();
        for member in members {
            match self.types.get(member) {
                Some(StaticType::Unknown) => return StaticType::Unknown,
                Some(StaticType::Never) => {}
                Some(StaticType::Union(nested)) => {
                    for nested_member in nested {
                        if let Some(nested_type) = self.types.get(*nested_member) {
                            let key = self.static_type_key(nested_type);
                            if seen.insert(key) {
                                flattened.push(*nested_member);
                            }
                        }
                    }
                }
                Some(static_type) => {
                    let key = self.static_type_key(static_type);
                    if seen.insert(key) {
                        flattened.push(member);
                    }
                }
                None => {}
            }
        }
        match flattened.as_slice() {
            [] => StaticType::Never,
            [only] => self.types.get(*only).cloned().unwrap_or(StaticType::Never),
            _ => {
                flattened.sort_by_key(|member| {
                    self.types
                        .get(*member)
                        .map_or_else(String::new, |member| self.static_type_key(member))
                });
                StaticType::Union(flattened)
            }
        }
    }

    fn static_type_key(&self, static_type: &StaticType) -> String {
        match static_type {
            StaticType::Unknown => "unknown".to_owned(),
            StaticType::Never => "never".to_owned(),
            StaticType::Void => "void".to_owned(),
            StaticType::Object => "object".to_owned(),
            StaticType::Function { signatures } => {
                let mut signatures = signatures
                    .iter()
                    .map(|signature| self.static_function_signature_key(signature))
                    .collect::<Vec<_>>();
                signatures.sort();
                format!("function:{{{}}}", signatures.join("|"))
            }
            StaticType::Tuple(elements) => format!(
                "tuple:[{}]",
                elements
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|element| self.static_type_key(element))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::ReadonlyTuple(elements) => format!(
                "readonly-tuple:[{}]",
                elements
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|element| self.static_type_key(element))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::Array(element) => format!(
                "array:{}",
                self.types
                    .get(*element)
                    .map_or_else(|| "?".to_owned(), |element| self.static_type_key(element))
            ),
            StaticType::ReadonlyArray(element) => format!(
                "readonly-array:{}",
                self.types
                    .get(*element)
                    .map_or_else(|| "?".to_owned(), |element| self.static_type_key(element))
            ),
            StaticType::Promise { value, error } => format!(
                "promise:<{},{}>",
                self.types
                    .get(*value)
                    .map_or_else(|| "?".to_owned(), |value| self.static_type_key(value)),
                self.types
                    .get(*error)
                    .map_or_else(|| "?".to_owned(), |error| self.static_type_key(error))
            ),
            StaticType::Class(name) => format!("class:{name}"),
            StaticType::GenericClass { name, arguments } => format!(
                "generic-class:{name}<{}>",
                arguments
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|argument| self.static_type_key(argument))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::Interface(name) => format!("interface:{name}"),
            StaticType::GenericInterface { name, arguments } => format!(
                "generic-interface:{name}<{}>",
                arguments
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|argument| self.static_type_key(argument))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::Intersection(members) => format!(
                "intersection:({})",
                members
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|member| self.static_type_key(member))
                    .collect::<Vec<_>>()
                    .join("&")
            ),
            StaticType::Union(members) => format!(
                "union:({})",
                members
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|member| self.static_type_key(member))
                    .collect::<Vec<_>>()
                    .join("|")
            ),
            StaticType::Boolean => "boolean".to_owned(),
            StaticType::Number => "number".to_owned(),
            StaticType::String => "string".to_owned(),
            StaticType::BigInt => "bigint".to_owned(),
            StaticType::Symbol => "symbol".to_owned(),
            StaticType::Null => "null".to_owned(),
            StaticType::Undefined => "undefined".to_owned(),
            StaticType::Literal(literal) => literal.key(),
            StaticType::Enum(name) => format!("enum:{name}"),
            StaticType::GenericEnum { name, arguments } => format!(
                "generic-enum:{name}<{}>",
                arguments
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|argument| self.static_type_key(argument))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        }
    }

    fn static_function_signature_key(&self, signature: &StaticFunctionSignature) -> String {
        format!(
            "{}{}({})->{}",
            if signature.is_construct {
                "new"
            } else {
                "call"
            },
            signature.constructor_owner.as_deref().unwrap_or(""),
            signature
                .parameters
                .iter()
                .map(|parameter| format!(
                    "{}{}:{}",
                    if parameter.is_rest { "..." } else { "" },
                    if parameter.optional { "?" } else { "" },
                    self.static_type_key_for_id(parameter.type_id)
                ))
                .collect::<Vec<_>>()
                .join(","),
            self.static_type_key_for_id(signature.return_type)
        )
    }

    fn set_binding_type(&mut self, name: &str, type_id: Option<usize>) {
        if let Some(binding) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.values.get_mut(name))
        {
            binding.type_id = type_id;
        }
    }

    fn mark_binding_constructible(&mut self, name: &str) {
        if let Some(binding) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.values.get_mut(name))
        {
            binding.constructible = true;
        }
    }

    fn binding_static_type(&self, binding: Binding) -> Option<StaticType> {
        binding
            .type_id
            .and_then(|index| self.types.get(index))
            .cloned()
    }

    fn constructor_owner_for_static_type(&self, type_id: usize) -> Option<String> {
        let StaticType::Function { signatures } = self.types.get(type_id)? else {
            return None;
        };
        let owners = signatures
            .iter()
            .filter(|signature| signature.is_construct)
            .filter_map(|signature| signature.constructor_owner.as_deref())
            .collect::<HashSet<_>>();
        if owners.len() != 1 {
            return None;
        }
        owners.into_iter().next().map(str::to_owned)
    }

    fn binding_constructor_owner(&self, binding: Binding) -> Option<String> {
        self.constructor_owner_for_static_type(binding.type_id?)
    }

    fn function_value_static_type(&mut self, name: &str) -> Option<usize> {
        let contracts = self.lookup_function_contracts(name)?;
        if contracts.is_empty() {
            return None;
        }
        let signatures = contracts
            .iter()
            .map(|contract| self.static_function_signature_for_contract(contract))
            .collect::<Vec<_>>();
        Some(self.intern_type(StaticType::Function { signatures }))
    }

    fn namespace_member_static_type(&mut self, namespace: &str, member: &str) -> Option<usize> {
        let value = self
            .namespace_members
            .get(namespace)
            .and_then(|members| members.get(member))
            .cloned()?;
        if let Some(type_id) = value.type_id {
            return Some(type_id);
        }
        let mut type_id = match value.declaration.as_ref()? {
            NamespaceValueDeclaration::Function(function) => self.callable_static_type(
                &function.type_parameters,
                &function.parameters,
                function.return_type.as_ref(),
                function.is_async,
            )?,
            NamespaceValueDeclaration::Class { canonical } => {
                self.constructor_static_type(canonical)
            }
            NamespaceValueDeclaration::Enum { canonical } => {
                self.intern_type(StaticType::Enum(canonical.clone()))
            }
            NamespaceValueDeclaration::Variable {
                type_node,
                initializer,
                ..
            } => {
                if let Some(type_node) = type_node {
                    self.static_type_for_annotation(type_node)?
                } else {
                    self.static_type_for_expression(initializer.as_ref()?)?
                }
            }
            NamespaceValueDeclaration::Expression(expression) => {
                self.static_type_for_expression(expression)?
            }
        };
        if value.kind == BindingKind::Let {
            type_id = self.widen_literal_type(type_id);
        }
        if let Some(stored) = self
            .namespace_members
            .get_mut(namespace)
            .and_then(|members| members.get_mut(member))
        {
            stored.type_id = Some(type_id);
        }
        Some(type_id)
    }

    fn namespace_path_key(&self, expression: &Expression) -> Option<String> {
        match &expression.kind {
            ExpressionKind::Parenthesized(inner) => self.namespace_path_key(inner),
            ExpressionKind::Identifier(identifier) => {
                let is_namespace = self.namespace_members.contains_key(&identifier.name)
                    || self
                        .lookup(&identifier.name)
                        .is_some_and(|binding| binding.kind == BindingKind::Namespace);
                is_namespace.then(|| identifier.name.clone())
            }
            ExpressionKind::Member {
                object, property, ..
            } => {
                let base = self.namespace_path_key(object)?;
                self.namespace_members
                    .get(&base)
                    .and_then(|members| members.get(&property.name))
                    .filter(|member| member.kind == BindingKind::Namespace)
                    .map(|_| join_namespace_path(&base, &property.name))
            }
            ExpressionKind::Index { object, index, .. } => {
                let ExpressionKind::StringLiteral(property) = &index.kind else {
                    return None;
                };
                let base = self.namespace_path_key(object)?;
                self.namespace_members
                    .get(&base)
                    .and_then(|members| members.get(&property.value))
                    .filter(|member| member.kind == BindingKind::Namespace)
                    .map(|_| join_namespace_path(&base, &property.value))
            }
            _ => None,
        }
    }

    fn namespace_member_expression_type(&mut self, expression: &Expression) -> Option<usize> {
        let (object, member) = match &expression.kind {
            ExpressionKind::Member {
                object, property, ..
            } => (object.as_ref(), property.name.as_str()),
            ExpressionKind::Index { object, index, .. } => {
                let ExpressionKind::StringLiteral(property) = &index.kind else {
                    return None;
                };
                (object.as_ref(), property.value.as_str())
            }
            ExpressionKind::Parenthesized(inner) => {
                return self.namespace_member_expression_type(inner);
            }
            _ => return None,
        };
        let namespace = self.namespace_path_key(object)?;
        self.namespace_member_static_type(&namespace, member)
    }

    fn namespace_object_type(&mut self, path: &[String]) -> Option<usize> {
        let Some((_, alias)) = self.import_type_query_alias(path) else {
            return Some(self.intern_type(StaticType::Object));
        };
        self.static_type_for_annotation(&alias.type_node)
            .or_else(|| Some(self.intern_type(StaticType::Object)))
    }

    fn import_type_query_alias(&self, path: &[String]) -> Option<(String, TypeAliasDeclaration)> {
        let qualified = path.join(".");
        if let Some(alias) = self.qualified_type_aliases.get(&qualified) {
            return Some((qualified, alias.clone()));
        }
        self.local_type_aliases.iter().rev().find_map(|scope| {
            scope
                .iter()
                .filter(|(name, _)| path.len() > 1 && name.ends_with(&format!(".{qualified}")))
                .map(|(name, alias)| (name.clone(), alias.clone()))
                .next()
        })
    }

    fn static_function_signature_for_contract(
        &mut self,
        contract: &CallableContract,
    ) -> StaticFunctionSignature {
        self.static_function_signature_for_contract_with_substitutions(contract, &HashMap::new())
    }

    fn static_function_signature_for_contract_with_substitutions(
        &mut self,
        contract: &CallableContract,
        base_substitutions: &HashMap<String, usize>,
    ) -> StaticFunctionSignature {
        let mut substitutions = base_substitutions.clone();
        for parameter in &contract.type_parameters {
            let unknown = self.intern_type(StaticType::Unknown);
            substitutions.insert(parameter.name.name.clone(), unknown);
        }
        let parameters = contract
            .parameters
            .iter()
            .map(|parameter| {
                let type_id = parameter
                    .type_node
                    .as_ref()
                    .and_then(|type_node| {
                        self.static_type_for_annotation_inner(
                            type_node,
                            &substitutions,
                            &mut HashSet::new(),
                        )
                    })
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                StaticFunctionParameter {
                    type_id,
                    optional: parameter.optional,
                    is_rest: parameter.is_rest,
                }
            })
            .collect();
        let mut return_type = contract.inferred_return_type.unwrap_or_else(|| {
            contract
                .return_type
                .as_ref()
                .and_then(|return_type| {
                    self.static_type_for_annotation_inner(
                        return_type,
                        &substitutions,
                        &mut HashSet::new(),
                    )
                })
                .unwrap_or_else(|| self.intern_type(StaticType::Unknown))
        });
        if contract.is_async
            && !matches!(
                self.types.get(return_type),
                Some(StaticType::Promise { .. })
            )
        {
            let error = self.intern_type(StaticType::Never);
            return_type = self.intern_type(StaticType::Promise {
                value: return_type,
                error,
            });
        }
        StaticFunctionSignature {
            parameters,
            return_type,
            is_construct: contract.is_construct,
            constructor_owner: None,
        }
    }

    fn callable_static_type(
        &mut self,
        type_parameters: &[TypeParameter],
        parameters: &[Parameter],
        return_type: Option<&TypeNode>,
        is_async: bool,
    ) -> Option<usize> {
        let contract = CallableContract {
            span: Span::empty(0),
            access: MemberAccess::Public,
            type_parameters: type_parameters.to_vec(),
            parameters: parameters
                .iter()
                .map(|parameter| ParameterContract {
                    span: parameter.span,
                    type_node: parameter.type_node.clone(),
                    optional: parameter.optional || parameter.default_value.is_some(),
                    is_rest: parameter.is_rest,
                })
                .collect(),
            return_type: return_type.cloned(),
            inferred_return_type: None,
            optional: false,
            is_async,
            is_construct: false,
        };
        let signature = self.static_function_signature_for_contract(&contract);
        Some(self.intern_type(StaticType::Function {
            signatures: vec![signature],
        }))
    }

    fn arrow_function_static_type(
        &mut self,
        arrow: &ArrowFunctionExpression,
        contextual: Option<&StaticFunctionSignature>,
    ) -> Option<usize> {
        if let Some(type_id) = self
            .expression_static_types
            .get(&(arrow.span.start, arrow.span.end))
            .copied()
        {
            return Some(type_id);
        }

        let parameters = arrow
            .parameters
            .iter()
            .enumerate()
            .map(|(index, parameter)| {
                let type_id = parameter
                    .type_node
                    .as_ref()
                    .and_then(|type_node| self.static_type_for_annotation(type_node))
                    .or_else(|| {
                        contextual
                            .and_then(|contextual| contextual.parameters.get(index))
                            .map(|parameter| parameter.type_id)
                    })
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                StaticFunctionParameter {
                    type_id,
                    optional: parameter.optional || parameter.default_value.is_some(),
                    is_rest: parameter.is_rest,
                }
            })
            .collect::<Vec<_>>();

        let annotated_return_type = arrow
            .return_type
            .as_ref()
            .and_then(|type_node| self.static_type_for_annotation(type_node));
        let mut return_type = annotated_return_type
            .or_else(|| {
                self.arrow_return_overrides
                    .get(&(arrow.span.start, arrow.span.end))
                    .copied()
            })
            .or_else(|| contextual.map(|contextual| contextual.return_type))
            .unwrap_or_else(|| match &arrow.body {
                ArrowFunctionBody::Expression(expression) => self
                    .static_type_for_expression(expression)
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown)),
                ArrowFunctionBody::Block(_) => self.intern_type(StaticType::Unknown),
            });
        if arrow.is_async
            && arrow.return_type.is_none()
            && !matches!(
                self.types.get(return_type),
                Some(StaticType::Promise { .. })
            )
        {
            let error = self.intern_type(StaticType::Never);
            return_type = self.intern_type(StaticType::Promise {
                value: return_type,
                error,
            });
        }

        Some(self.intern_type(StaticType::Function {
            signatures: vec![StaticFunctionSignature {
                parameters,
                return_type,
                is_construct: false,
                constructor_owner: None,
            }],
        }))
    }

    fn static_type_for_annotation(&mut self, type_node: &TypeNode) -> Option<usize> {
        self.static_type_for_annotation_inner(type_node, &HashMap::new(), &mut HashSet::new())
    }

    fn static_type_for_annotation_inner(
        &mut self,
        type_node: &TypeNode,
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        if let TypeNodeKind::TypeQuery(query) = &type_node.kind {
            let type_id = self.static_type_for_type_query(query)?;
            if !matches!(&query.operand, TypeQueryOperand::Import(_)) {
                return Some(type_id);
            }
            return Some(type_id);
        }
        if let TypeNodeKind::Named { name, arguments } = &type_node.kind {
            if let Some(type_id) = substitutions.get(&name.name) {
                return Some(*type_id);
            }
            if let Some(alias) = self.import_type_query_aliases.get(&name.name).cloned() {
                return self.static_type_for_annotation_inner(
                    &alias.type_node,
                    substitutions,
                    expanding_aliases,
                );
            }
            if let Some(type_alias) = self.lookup_type_alias(&name.name) {
                return self.static_type_for_alias_annotation(
                    &type_alias,
                    arguments,
                    substitutions,
                    expanding_aliases,
                );
            }
            let binding = self.lookup_type_binding(&name.name);
            let canonical = binding
                .as_ref()
                .and_then(|binding| binding.canonical.clone());
            if let Some(type_alias) = canonical
                .as_deref()
                .and_then(|canonical| self.lookup_type_alias(canonical))
            {
                return self.static_type_for_alias_annotation(
                    &type_alias,
                    arguments,
                    substitutions,
                    expanding_aliases,
                );
            }
            if let Some(utility) = binding
                .as_ref()
                .filter(|binding| binding.kind == TypeBindingKind::Import)
                .and_then(|binding| binding.canonical.as_deref())
                .and_then(standard_type_utility_name)
            {
                return self.compute_standard_type_utility_type(
                    utility,
                    arguments,
                    substitutions,
                    expanding_aliases,
                );
            }
            if canonical.as_deref() == Some("Intersection") {
                let mut members = Vec::new();
                for argument in arguments.iter().take(2) {
                    members.push(self.static_type_for_annotation_inner(
                        argument,
                        substitutions,
                        expanding_aliases,
                    )?);
                }
                while members.len() < 2 {
                    members.push(self.intern_type(StaticType::Unknown));
                }
                return Some(self.intern_intersection(members));
            }
            if let Some(transparent) = self.transparent_interfaces.get(&name.name).cloned() {
                return self.expand_transparent_interface(
                    &transparent,
                    arguments,
                    substitutions,
                    expanding_aliases,
                );
            }
            if let Some(interface) = self.type_computations.get(&name.name).cloned() {
                if let Some(type_id) = self.evaluate_type_computation(
                    &interface,
                    arguments,
                    substitutions,
                    expanding_aliases,
                ) {
                    return Some(type_id);
                }
            }
        }
        if let TypeNodeKind::Qualified { name, arguments } = &type_node.kind {
            if let Some(utility) = self
                .canonical_std_type_name(name)
                .and_then(standard_type_utility_name)
            {
                return self.compute_standard_type_utility_type(
                    utility,
                    arguments,
                    substitutions,
                    expanding_aliases,
                );
            }
            if let Some((first, rest)) = name.segments.split_first() {
                if let Some(alias) = self.import_type_query_aliases.get(&first.name).cloned() {
                    let TypeNodeKind::TypeQuery(query) = &alias.type_node.kind else {
                        return None;
                    };
                    let is_import_query = matches!(query.operand, TypeQueryOperand::Import(_));
                    if is_import_query {
                        let parts = [alias.name.name.clone()]
                            .into_iter()
                            .chain(rest.iter().map(|segment| segment.name.clone()))
                            .collect::<Vec<_>>();
                        let qualified = parts.join(".");
                        let named = TypeNode {
                            span: type_node.span,
                            kind: TypeNodeKind::Named {
                                name: Identifier {
                                    span: type_node.span,
                                    name: qualified.clone(),
                                },
                                arguments: arguments.clone(),
                            },
                        };
                        return self.static_type_for_annotation_inner(
                            &named,
                            substitutions,
                            expanding_aliases,
                        );
                    }
                }
            }
            if let Some(enum_name) = self.enum_key_for_entity_name(name) {
                let arguments = type_node_arguments(type_node)
                    .iter()
                    .map(|argument| {
                        self.static_type_for_annotation_inner(
                            argument,
                            substitutions,
                            expanding_aliases,
                        )
                    })
                    .collect::<Option<Vec<_>>>();
                if let Some(arguments) = arguments {
                    return Some(self.enum_type_with_arguments(&enum_name, arguments));
                }
                return Some(self.intern_type(StaticType::Enum(enum_name)));
            }
            let qualified = entity_name_key(name);
            if let Some(binding) = self.qualified_types.get(&qualified).cloned() {
                if binding.kind != TypeBindingKind::Namespace {
                    let canonical = binding.canonical.unwrap_or(qualified.clone());
                    let named = TypeNode {
                        span: type_node.span,
                        kind: TypeNodeKind::Named {
                            name: Identifier {
                                span: name.span,
                                name: canonical,
                            },
                            arguments: arguments.clone(),
                        },
                    };
                    return self.static_type_for_annotation_inner(
                        &named,
                        substitutions,
                        expanding_aliases,
                    );
                }
            }
        }

        let static_type = match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                let canonical = self
                    .lookup_type_binding(&name.name)
                    .and_then(|binding| binding.canonical);
                match canonical.as_deref().unwrap_or(&name.name) {
                    "Number" => StaticType::Number,
                    "String" => StaticType::String,
                    "Boolean" => StaticType::Boolean,
                    "BigInt" => StaticType::BigInt,
                    "Symbol" => StaticType::Symbol,
                    "Object" => StaticType::Object,
                    "unknown" => StaticType::Unknown,
                    "never" => StaticType::Never,
                    "void" => StaticType::Void,
                    "null" => StaticType::Null,
                    "undefined" => StaticType::Undefined,
                    "Array" => {
                        let element = arguments
                            .first()
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                        StaticType::Array(element)
                    }
                    "ReadonlyArray" => {
                        let element = arguments
                            .first()
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                        StaticType::ReadonlyArray(element)
                    }
                    "Promise" => {
                        let value = arguments
                            .first()
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                        let error = arguments
                            .get(1)
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Never));
                        StaticType::Promise { value, error }
                    }
                    "Optional" | "Nullable" | "Nullish" => {
                        let inner = arguments
                            .first()
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                        let null = self.intern_type(StaticType::Null);
                        let undefined = self.intern_type(StaticType::Undefined);
                        return Some(match canonical.as_deref().unwrap_or(&name.name) {
                            "Nullable" => self.intern_union([inner, null]),
                            "Nullish" => self.intern_union([inner, null, undefined]),
                            _ => self.intern_union([inner, undefined]),
                        });
                    }
                    "Union" if arguments.len() == 2 => {
                        let left = self.static_type_for_annotation_inner(
                            &arguments[0],
                            substitutions,
                            expanding_aliases,
                        )?;
                        let right = self.static_type_for_annotation_inner(
                            &arguments[1],
                            substitutions,
                            expanding_aliases,
                        )?;
                        return Some(self.intern_union([left, right]));
                    }
                    "Awaitable" => {
                        let value = arguments
                            .first()
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                        let error = arguments
                            .get(1)
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Never));
                        let promise = self.intern_type(StaticType::Promise { value, error });
                        return Some(self.intern_union([value, promise]));
                    }
                    name if self.enums.contains_key(name) => {
                        let enum_name = self
                            .canonical_enum_type_name(name)
                            .unwrap_or_else(|| name.to_owned());
                        let arguments = arguments
                            .iter()
                            .map(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .collect::<Option<Vec<_>>>();
                        let Some(mut arguments) = arguments else {
                            return Some(self.intern_type(StaticType::Enum(enum_name)));
                        };
                        let parameter_count = self
                            .enums
                            .get(&enum_name)
                            .map(|info| info.type_parameter_names.len())
                            .unwrap_or(0);
                        while arguments.len() < parameter_count {
                            arguments.push(self.intern_type(StaticType::Unknown));
                        }
                        return Some(self.enum_type_with_arguments(&enum_name, arguments));
                    }
                    name if self.interfaces.contains_key(name) => {
                        if name == "Intersection" {
                            return None;
                        }
                        let parameters = self
                            .interfaces
                            .get(name)
                            .map(|info| info.type_parameters.clone())
                            .unwrap_or_default();
                        if parameters.is_empty() {
                            StaticType::Interface(name.to_owned())
                        } else {
                            let mut resolved = Vec::new();
                            let mut complete = true;
                            for (index, parameter) in parameters.iter().enumerate() {
                                let argument = arguments.get(index).or(parameter.default.as_ref());
                                let Some(argument) = argument else {
                                    complete = false;
                                    break;
                                };
                                let Some(type_id) = self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                ) else {
                                    complete = false;
                                    break;
                                };
                                resolved.push(type_id);
                            }
                            if complete {
                                StaticType::GenericInterface {
                                    name: name.to_owned(),
                                    arguments: resolved,
                                }
                            } else {
                                StaticType::Interface(name.to_owned())
                            }
                        }
                    }
                    name if self.classes.contains_key(name) => {
                        let parameters = self
                            .classes
                            .get(name)
                            .map(|info| info.type_parameters.clone())
                            .unwrap_or_default();
                        if parameters.is_empty() {
                            StaticType::Class(name.to_owned())
                        } else {
                            let mut resolved = Vec::new();
                            let mut complete = true;
                            for (index, parameter) in parameters.iter().enumerate() {
                                let argument = arguments.get(index).or(parameter.default.as_ref());
                                let Some(argument) = argument else {
                                    complete = false;
                                    break;
                                };
                                let Some(type_id) = self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                ) else {
                                    complete = false;
                                    break;
                                };
                                resolved.push(type_id);
                            }
                            if complete {
                                StaticType::GenericClass {
                                    name: name.to_owned(),
                                    arguments: resolved,
                                }
                            } else {
                                StaticType::Class(name.to_owned())
                            }
                        }
                    }
                    name if stdlib::export_by_name(name)
                        .is_some_and(|export| export.has_type()) =>
                    {
                        let export = stdlib::export_by_name(name)
                            .expect("standard export was checked by the match guard");
                        let resolved = arguments
                            .iter()
                            .map(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .collect::<Option<Vec<_>>>();
                        match (resolved, export.constructible) {
                            (Some(arguments), true) if !arguments.is_empty() => {
                                StaticType::GenericClass {
                                    name: name.to_owned(),
                                    arguments,
                                }
                            }
                            (Some(arguments), false) if !arguments.is_empty() => {
                                StaticType::GenericInterface {
                                    name: name.to_owned(),
                                    arguments,
                                }
                            }
                            (_, true) => StaticType::Class(name.to_owned()),
                            (_, false) => StaticType::Interface(name.to_owned()),
                        }
                    }
                    _ => return None,
                }
            }
            TypeNodeKind::Parenthesized(inner) => {
                return self.static_type_for_annotation_inner(
                    inner,
                    substitutions,
                    expanding_aliases,
                );
            }
            TypeNodeKind::Readonly(inner) => {
                return match &inner.kind {
                    TypeNodeKind::Array(element) => self
                        .static_type_for_annotation_inner(element, substitutions, expanding_aliases)
                        .map(|element| self.intern_type(StaticType::ReadonlyArray(element))),
                    TypeNodeKind::Tuple(elements) if tuple_has_static_length(elements) => {
                        let element_types = elements
                            .iter()
                            .map(|element| {
                                self.static_type_for_annotation_inner(
                                    element,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .collect::<Option<Vec<_>>>()?;
                        Some(self.intern_type(StaticType::ReadonlyTuple(element_types)))
                    }
                    _ => self.static_type_for_annotation_inner(
                        inner,
                        substitutions,
                        expanding_aliases,
                    ),
                };
            }
            TypeNodeKind::Literal(literal) => {
                return static_literal_from_type_literal(literal)
                    .map(|literal| self.intern_type(literal));
            }
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                return self.evaluate_indexed_access_type(
                    object_type,
                    index_type,
                    substitutions,
                    expanding_aliases,
                );
            }
            TypeNodeKind::Tuple(elements) if tuple_has_static_length(elements) => {
                let element_types = elements
                    .iter()
                    .map(|element| {
                        self.static_type_for_annotation_inner(
                            element,
                            substitutions,
                            expanding_aliases,
                        )
                    })
                    .collect::<Option<Vec<_>>>()?;
                StaticType::Tuple(element_types)
            }
            TypeNodeKind::Array(inner) => {
                let element =
                    self.static_type_for_annotation_inner(inner, substitutions, expanding_aliases)?;
                StaticType::Array(element)
            }
            TypeNodeKind::Function(function) => {
                let mut function_substitutions = substitutions.clone();
                for parameter in &function.type_parameters {
                    let unknown = self.intern_type(StaticType::Unknown);
                    function_substitutions.insert(parameter.name.name.clone(), unknown);
                }
                let parameters = function
                    .parameters
                    .iter()
                    .map(|parameter| {
                        self.static_type_for_annotation_inner(
                            &parameter.type_node,
                            &function_substitutions,
                            expanding_aliases,
                        )
                        .map(|type_id| StaticFunctionParameter {
                            type_id,
                            optional: parameter.optional,
                            is_rest: parameter.is_rest,
                        })
                        .unwrap_or_else(|| StaticFunctionParameter {
                            type_id: self.intern_type(StaticType::Unknown),
                            optional: parameter.optional,
                            is_rest: parameter.is_rest,
                        })
                    })
                    .collect();
                let return_type = self
                    .static_type_for_annotation_inner(
                        &function.type_node,
                        &function_substitutions,
                        expanding_aliases,
                    )
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                StaticType::Function {
                    signatures: vec![StaticFunctionSignature {
                        parameters,
                        return_type,
                        is_construct: function.is_construct,
                        constructor_owner: None,
                    }],
                }
            }
            _ => return None,
        };
        Some(self.intern_type(static_type))
    }

    fn expand_transparent_interface(
        &mut self,
        interface: &TransparentInterface,
        arguments: &[TypeNode],
        outer_substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        let mut substitutions = outer_substitutions.clone();
        for (index, parameter) in interface.type_parameters.iter().enumerate() {
            let argument = arguments.get(index).or(parameter.default.as_ref());
            let Some(argument) = argument else {
                continue;
            };
            if let Some(type_id) =
                self.static_type_for_annotation_inner(argument, &substitutions, expanding_aliases)
            {
                substitutions.insert(parameter.name.name.clone(), type_id);
            }
        }
        let mut constraints = Vec::new();
        for constraint in &interface.constraints {
            constraints.push(self.static_type_for_annotation_inner(
                constraint,
                &substitutions,
                expanding_aliases,
            )?);
        }
        Some(self.intern_intersection(constraints))
    }

    fn static_type_for_alias_annotation(
        &mut self,
        type_alias: &TypeAliasDeclaration,
        arguments: &[TypeNode],
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        let alias_name = type_alias.name.name.clone();
        if !expanding_aliases.insert(alias_name.clone()) {
            return None;
        }

        let mut alias_substitutions = substitutions.clone();
        for (index, parameter) in type_alias.type_parameters.iter().enumerate() {
            let argument = arguments.get(index).or(parameter.default.as_ref());
            let Some(argument) = argument else {
                expanding_aliases.remove(&alias_name);
                return None;
            };
            let Some(type_id) = self.static_type_for_annotation_inner(
                argument,
                &alias_substitutions,
                expanding_aliases,
            ) else {
                expanding_aliases.remove(&alias_name);
                return None;
            };
            alias_substitutions.insert(parameter.name.name.clone(), type_id);
        }

        let result = self.static_type_for_annotation_inner(
            &type_alias.type_node,
            &alias_substitutions,
            expanding_aliases,
        );
        expanding_aliases.remove(&alias_name);
        result
    }

    fn evaluate_indexed_access_type(
        &mut self,
        object_type: &TypeNode,
        index_type: &TypeNode,
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        let span = index_type.span;
        let object_type =
            self.static_type_for_annotation_inner(object_type, substitutions, expanding_aliases)?;
        let index_type =
            self.static_type_for_annotation_inner(index_type, substitutions, expanding_aliases)?;
        self.evaluate_indexed_access_type_ids(object_type, index_type, span)
    }

    fn evaluate_indexed_access_type_ids(
        &mut self,
        object_type: usize,
        index_type: usize,
        span: Span,
    ) -> Option<usize> {
        if let Some(StaticType::Union(indexes)) = self.types.get(index_type).cloned() {
            let mut results = Vec::new();
            for index in indexes {
                results.push(self.evaluate_indexed_access_type_ids(object_type, index, span)?);
            }
            return Some(self.intern_union(results));
        }
        if let Some(StaticType::Union(objects)) = self.types.get(object_type).cloned() {
            let mut results = Vec::new();
            for object in objects {
                results.push(self.evaluate_indexed_access_type_ids(object, index_type, span)?);
            }
            return Some(self.intern_union(results));
        }

        let object = self.types.get(object_type).cloned()?;
        let index = self.types.get(index_type).cloned()?;
        match object {
            StaticType::Tuple(elements) => {
                self.evaluate_tuple_indexed_access(&elements, &index, span)
            }
            StaticType::ReadonlyTuple(elements) => {
                self.evaluate_tuple_indexed_access(&elements, &index, span)
            }
            StaticType::Array(element) | StaticType::ReadonlyArray(element) => {
                self.evaluate_array_indexed_access(element, &index, span)
            }
            StaticType::Class(name) => {
                self.evaluate_named_indexed_access(&name, &[], &index, false, span)
            }
            StaticType::GenericClass { name, arguments } => {
                self.evaluate_named_indexed_access(&name, &arguments, &index, false, span)
            }
            StaticType::Interface(name) => {
                self.evaluate_named_indexed_access(&name, &[], &index, true, span)
            }
            StaticType::GenericInterface { name, arguments } => {
                self.evaluate_named_indexed_access(&name, &arguments, &index, true, span)
            }
            StaticType::String | StaticType::Literal(StaticLiteral::String(_)) => match index {
                StaticType::Number => Some(self.intern_type(StaticType::String)),
                StaticType::Literal(StaticLiteral::Number(value)) => {
                    match literal_number_index(&value) {
                        Some(index) if index >= 0 => Some(self.intern_type(StaticType::String)),
                        Some(index) => {
                            self.report_indexed_access_error(
                                    span,
                                    "indexed-access-invalid-index",
                                    format!(
                                        "string indexed access requires a non-negative integer literal, but received `{index}`"
                                    ),
                                );
                            None
                        }
                        None => {
                            self.report_indexed_access_error(
                                span,
                                "indexed-access-invalid-index",
                                "string indexed access requires a finite integer literal index",
                            );
                            None
                        }
                    }
                }
                _ => {
                    self.report_indexed_access_error(
                        span,
                        "indexed-access-invalid-index",
                        "string indexed access only supports a Number index",
                    );
                    None
                }
            },
            StaticType::Unknown => Some(self.intern_type(StaticType::Unknown)),
            StaticType::Never => Some(self.intern_type(StaticType::Never)),
            _ => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-unsupported",
                    format!(
                        "type `{}` does not support indexed access",
                        self.display_static_type(object_type)
                    ),
                );
                None
            }
        }
    }

    fn evaluate_tuple_indexed_access(
        &mut self,
        elements: &[usize],
        index: &StaticType,
        span: Span,
    ) -> Option<usize> {
        match index {
            StaticType::Number => Some(self.intern_union(elements.iter().copied())),
            StaticType::Literal(StaticLiteral::Number(value)) => {
                let Some(index) = literal_number_index(value) else {
                    self.report_indexed_access_error(
                        span,
                        "indexed-access-invalid-index",
                        "tuple indexed access requires a finite integer literal index",
                    );
                    return None;
                };
                if index < 0 || index as usize >= elements.len() {
                    self.report_indexed_access_error(
                        span,
                        "indexed-access-out-of-bounds",
                        format!(
                            "tuple index {index} is out of bounds; the tuple has {} element(s)",
                            elements.len()
                        ),
                    );
                    return None;
                }
                elements.get(index as usize).copied()
            }
            _ => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-invalid-index",
                    "tuple indexed access only supports a Number or integer literal index",
                );
                None
            }
        }
    }

    fn evaluate_array_indexed_access(
        &mut self,
        element: usize,
        index: &StaticType,
        span: Span,
    ) -> Option<usize> {
        match index {
            StaticType::Number => Some(element),
            StaticType::Literal(StaticLiteral::Number(value)) => {
                let Some(index) = literal_number_index(value) else {
                    self.report_indexed_access_error(
                        span,
                        "indexed-access-invalid-index",
                        "array indexed access requires a finite integer literal index",
                    );
                    return None;
                };
                if index < 0 {
                    self.report_indexed_access_error(
                        span,
                        "indexed-access-invalid-index",
                        format!("array index {index} must be non-negative"),
                    );
                    return None;
                }
                Some(element)
            }
            _ => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-invalid-index",
                    "array indexed access only supports a Number or integer literal index",
                );
                None
            }
        }
    }

    fn evaluate_named_indexed_access(
        &mut self,
        name: &str,
        arguments: &[usize],
        index: &StaticType,
        is_interface: bool,
        span: Span,
    ) -> Option<usize> {
        let member = match index {
            StaticType::Literal(StaticLiteral::String(member)) => member.as_str(),
            StaticType::String => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-invalid-index",
                    "arbitrary String indexes are not supported; use a string literal member name",
                );
                return None;
            }
            _ => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-invalid-index",
                    if is_interface {
                        "interface indexed access requires a string literal member name"
                    } else {
                        "class indexed access requires a string literal member name"
                    },
                );
                return None;
            }
        };

        let Some((owner, _, access)) = self.find_member_with_position(name, member, false) else {
            self.report_indexed_access_error(
                span,
                "indexed-access-member-missing",
                format!("type `{name}` has no instance member `{member}` for indexed access"),
            );
            return None;
        };
        if !self.indexed_access_member_visible(&owner, member, access, span) {
            return None;
        }

        let substitutions = self.class_type_substitutions(name, arguments);
        match self.class_member_contract(name, member, &mut HashSet::new()) {
            Some(ClassMemberContract::Property(property)) => {
                let mut property_type = property
                    .type_node
                    .as_ref()
                    .and_then(|type_node| {
                        self.static_type_for_annotation_inner(
                            type_node,
                            &substitutions,
                            &mut HashSet::new(),
                        )
                    })
                    .or_else(|| {
                        property
                            .initializer
                            .as_ref()
                            .and_then(|initializer| self.static_type_for_expression(initializer))
                    });
                if property.optional {
                    if let Some(type_id) = property_type {
                        let undefined = self.intern_type(StaticType::Undefined);
                        property_type = Some(self.intern_union([type_id, undefined]));
                    }
                }
                property_type
            }
            Some(ClassMemberContract::Method(_)) => Some(self.intern_type(StaticType::Unknown)),
            None => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-member-missing",
                    format!("type `{name}` has no visible member `{member}`"),
                );
                None
            }
        }
    }

    fn indexed_access_member_visible(
        &mut self,
        owner: &str,
        member: &str,
        access: MemberAccess,
        span: Span,
    ) -> bool {
        let current = self.class_context().map(|context| context.name.clone());
        match access {
            MemberAccess::Public => true,
            MemberAccess::Private if current.as_deref() == Some(owner) => true,
            MemberAccess::Private => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-private-member",
                    format!(
                        "private member `{}` is not accessible through indexed access outside class `{owner}`",
                        display_member_name(owner, member)
                    ),
                );
                false
            }
            MemberAccess::Protected
                if current
                    .as_deref()
                    .is_some_and(|current| self.class_derives_from(current, owner)) =>
            {
                true
            }
            MemberAccess::Protected => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-protected-member",
                    format!(
                        "protected member `{}` is only accessible through indexed access inside class `{owner}` or its subclasses",
                        display_member_name(owner, member)
                    ),
                );
                false
            }
        }
    }

    fn report_indexed_access_error(
        &mut self,
        span: Span,
        code: &'static str,
        message: impl Into<String>,
    ) {
        if self
            .reported_indexed_access_errors
            .insert((span.start, span.end, code))
        {
            self.diagnostics
                .push(Diagnostic::error_with_code(span, code, message));
        }
    }

    fn evaluate_type_computation(
        &mut self,
        interface: &InterfaceDeclaration,
        arguments: &[TypeNode],
        outer_substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        let mut substitutions = outer_substitutions.clone();
        for (index, parameter) in interface.type_parameters.iter().enumerate() {
            let argument = arguments.get(index).or(parameter.default.as_ref())?;
            let type_id =
                self.static_type_for_annotation_inner(argument, &substitutions, expanding_aliases)?;
            if let Some(constraint) = &parameter.constraint {
                let constraint_type = self.static_type_for_annotation_inner(
                    constraint,
                    &substitutions,
                    expanding_aliases,
                )?;
                if !self.static_types_compatible(constraint_type, type_id) {
                    return None;
                }
            }
            substitutions.insert(parameter.name.name.clone(), type_id);
        }

        let argument_keys = interface
            .type_parameters
            .iter()
            .filter_map(|parameter| substitutions.get(&parameter.name.name).copied())
            .map(|type_id| self.static_type_key_for_id(type_id))
            .collect::<Vec<_>>()
            .join(",");
        let cache_key = format!("{}<{argument_keys}>", interface.name.name);
        if let Some(cached) = self.type_computation_cache.get(&cache_key) {
            return *cached;
        }
        if !expanding_aliases.insert(format!("type-computation:{cache_key}")) {
            self.diagnostics.push(Diagnostic::error_with_code(
                interface.span,
                "type-computation-cycle",
                format!(
                    "type computation `{}` recursively instantiates itself without a terminating case",
                    interface.name.name
                ),
            ));
            return None;
        }
        if self.type_computation_depth >= 64 {
            self.diagnostics.push(Diagnostic::error_with_code(
                interface.span,
                "type-computation-budget",
                format!(
                    "type computation `{}` exceeded the instantiation budget",
                    interface.name.name
                ),
            ));
            expanding_aliases.remove(&format!("type-computation:{cache_key}"));
            return None;
        }

        self.type_computation_depth += 1;
        let result = if let Some(block) = &interface.type_computation {
            match self.evaluate_type_computation_block(block, &mut substitutions, expanding_aliases)
            {
                TypeEvaluationFlow::Return(type_id) | TypeEvaluationFlow::Value(type_id) => {
                    Some(type_id)
                }
                TypeEvaluationFlow::FallsThrough => None,
            }
        } else {
            self.evaluate_type_computation_members(
                &interface.members,
                &mut substitutions,
                expanding_aliases,
            )
        };
        self.type_computation_depth -= 1;
        expanding_aliases.remove(&format!("type-computation:{cache_key}"));
        if result.is_some() {
            self.type_computation_cache.insert(cache_key, result);
        }
        result
    }

    fn evaluate_type_computation_members(
        &mut self,
        members: &[InterfaceMember],
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        self.local_type_aliases.push(HashMap::new());
        let mut result = None;
        for member in members {
            match &member.kind {
                InterfaceMemberKind::TypeAlias(type_alias) => {
                    if let Some(aliases) = self.local_type_aliases.last_mut() {
                        aliases.insert(type_alias.name.name.clone(), type_alias.clone());
                    }
                }
                InterfaceMemberKind::Return(return_type) => {
                    match self.evaluate_type_node_flow(
                        &return_type.type_node,
                        substitutions,
                        expanding_aliases,
                    ) {
                        TypeEvaluationFlow::Return(type_id)
                        | TypeEvaluationFlow::Value(type_id) => {
                            result = Some(type_id);
                        }
                        TypeEvaluationFlow::FallsThrough => {}
                    }
                    break;
                }
                _ => {}
            }
        }
        self.local_type_aliases.pop();
        result
    }

    fn evaluate_type_computation_block(
        &mut self,
        block: &TypeComputationBlock,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> TypeEvaluationFlow {
        self.local_type_aliases.push(HashMap::new());
        let mut flow = TypeEvaluationFlow::FallsThrough;
        for statement in &block.statements {
            match statement {
                TypeComputationStatement::TypeAlias(type_alias) => {
                    if let Some(aliases) = self.local_type_aliases.last_mut() {
                        aliases.insert(type_alias.name.name.clone(), type_alias.clone());
                    }
                }
                TypeComputationStatement::Return(return_type) => {
                    flow = match self.evaluate_type_node_flow(
                        &return_type.type_node,
                        substitutions,
                        expanding_aliases,
                    ) {
                        TypeEvaluationFlow::Value(type_id) => TypeEvaluationFlow::Return(type_id),
                        TypeEvaluationFlow::Return(type_id) => TypeEvaluationFlow::Return(type_id),
                        TypeEvaluationFlow::FallsThrough => TypeEvaluationFlow::FallsThrough,
                    };
                    break;
                }
                TypeComputationStatement::If(if_statement) => {
                    let condition = self.evaluate_type_computation_condition(
                        &if_statement.condition,
                        substitutions,
                        expanding_aliases,
                    );
                    let branch = match condition {
                        Some(true) => Some(TypeComputationStatement::Block(
                            if_statement.then_branch.clone(),
                        )),
                        Some(false) => if_statement.else_branch.as_deref().cloned(),
                        None => None,
                    };
                    if let Some(branch) = branch {
                        let branch_flow = match branch {
                            TypeComputationStatement::Block(block) => self
                                .evaluate_type_computation_block(
                                    &block,
                                    substitutions,
                                    expanding_aliases,
                                ),
                            statement => self.evaluate_type_computation_statement(
                                &statement,
                                substitutions,
                                expanding_aliases,
                            ),
                        };
                        if !matches!(branch_flow, TypeEvaluationFlow::FallsThrough) {
                            flow = branch_flow;
                            break;
                        }
                    }
                }
                TypeComputationStatement::Block(nested) => {
                    let nested_flow = self.evaluate_type_computation_block(
                        nested,
                        substitutions,
                        expanding_aliases,
                    );
                    if !matches!(nested_flow, TypeEvaluationFlow::FallsThrough) {
                        flow = nested_flow;
                        break;
                    }
                }
            }
        }
        self.local_type_aliases.pop();
        flow
    }

    fn evaluate_type_computation_statement(
        &mut self,
        statement: &TypeComputationStatement,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> TypeEvaluationFlow {
        match statement {
            TypeComputationStatement::TypeAlias(type_alias) => {
                if let Some(aliases) = self.local_type_aliases.last_mut() {
                    aliases.insert(type_alias.name.name.clone(), type_alias.clone());
                }
                TypeEvaluationFlow::FallsThrough
            }
            TypeComputationStatement::Return(return_type) => {
                match self.evaluate_type_node_flow(
                    &return_type.type_node,
                    substitutions,
                    expanding_aliases,
                ) {
                    TypeEvaluationFlow::Value(type_id) => TypeEvaluationFlow::Return(type_id),
                    flow => flow,
                }
            }
            TypeComputationStatement::If(if_statement) => {
                let condition = self.evaluate_type_computation_condition(
                    &if_statement.condition,
                    substitutions,
                    expanding_aliases,
                );
                let branch = match condition {
                    Some(true) => Some(TypeComputationStatement::Block(
                        if_statement.then_branch.clone(),
                    )),
                    Some(false) => if_statement.else_branch.as_deref().cloned(),
                    None => None,
                };
                branch.map_or(TypeEvaluationFlow::FallsThrough, |branch| {
                    self.evaluate_type_computation_statement(
                        &branch,
                        substitutions,
                        expanding_aliases,
                    )
                })
            }
            TypeComputationStatement::Block(block) => {
                self.evaluate_type_computation_block(block, substitutions, expanding_aliases)
            }
        }
    }

    fn evaluate_type_node_flow(
        &mut self,
        type_node: &TypeNode,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> TypeEvaluationFlow {
        match &type_node.kind {
            TypeNodeKind::Parenthesized(inner) => {
                self.evaluate_type_node_flow(inner, substitutions, expanding_aliases)
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                let condition = self.evaluate_type_comparison(
                    check_type,
                    TypeComparisonOperator::InstanceOf,
                    extends_type,
                    substitutions,
                    expanding_aliases,
                );
                match condition {
                    Some(true) => {
                        self.evaluate_type_node_flow(true_type, substitutions, expanding_aliases)
                    }
                    Some(false) => {
                        self.evaluate_type_node_flow(false_type, substitutions, expanding_aliases)
                    }
                    None => TypeEvaluationFlow::FallsThrough,
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.evaluate_type_match(match_expression, substitutions, expanding_aliases)
            }
            _ => match self.static_type_for_annotation_inner(
                type_node,
                substitutions,
                expanding_aliases,
            ) {
                Some(type_id) => TypeEvaluationFlow::Value(type_id),
                None => TypeEvaluationFlow::FallsThrough,
            },
        }
    }

    fn evaluate_type_computation_condition(
        &mut self,
        type_node: &TypeNode,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<bool> {
        let result = self.evaluate_type_condition(type_node, substitutions, expanding_aliases);
        if result.is_none() {
            let code = "type-computation-condition";
            if self.reported_expression_errors.insert((
                type_node.span.start,
                type_node.span.end,
                code,
            )) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    type_node.span,
                    code,
                    "type computation condition could not be evaluated; use a boolean literal or an `instanceof`/`==` comparison whose operand types resolve",
                ));
            }
        }
        result
    }

    fn evaluate_type_condition(
        &mut self,
        type_node: &TypeNode,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<bool> {
        match &type_node.kind {
            TypeNodeKind::Parenthesized(inner) => {
                self.evaluate_type_condition(inner, substitutions, expanding_aliases)
            }
            TypeNodeKind::Literal(TypeLiteral::Boolean(value)) => Some(*value),
            TypeNodeKind::Comparison {
                left,
                operator,
                right,
            } => self.evaluate_type_comparison(
                left,
                *operator,
                right,
                substitutions,
                expanding_aliases,
            ),
            _ => None,
        }
    }

    fn evaluate_type_comparison(
        &mut self,
        left: &TypeNode,
        operator: TypeComparisonOperator,
        right: &TypeNode,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<bool> {
        let left = self.static_type_for_annotation_inner(left, substitutions, expanding_aliases)?;
        let right =
            self.static_type_for_annotation_inner(right, substitutions, expanding_aliases)?;
        Some(match operator {
            TypeComparisonOperator::InstanceOf => self.static_types_compatible(right, left),
            TypeComparisonOperator::Equal => {
                self.static_types_compatible(left, right)
                    && self.static_types_compatible(right, left)
            }
        })
    }

    fn evaluate_type_match(
        &mut self,
        match_expression: &TypeMatchExpression,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> TypeEvaluationFlow {
        let Some(subject_type) = self.static_type_for_annotation_inner(
            &match_expression.subject,
            substitutions,
            expanding_aliases,
        ) else {
            return TypeEvaluationFlow::FallsThrough;
        };
        let domain = self
            .match_domain_for_static_type(subject_type, true)
            .expect("type-level match domains are always checkable");
        self.check_type_match_exhaustiveness_for_domain(match_expression, domain, subject_type);

        let subject_members = match self.types.get(subject_type).cloned() {
            Some(StaticType::Union(members)) => members,
            Some(StaticType::Never) => return TypeEvaluationFlow::Value(subject_type),
            Some(StaticType::Enum(name)) => self
                .transparent_enum_member_types(&name, &[])
                .unwrap_or_else(|| vec![subject_type]),
            Some(StaticType::GenericEnum { name, arguments }) => self
                .transparent_enum_member_types(&name, &arguments)
                .unwrap_or_else(|| vec![subject_type]),
            Some(StaticType::Boolean) => {
                let true_type = self.intern_type(StaticType::Literal(StaticLiteral::Boolean(true)));
                let false_type =
                    self.intern_type(StaticType::Literal(StaticLiteral::Boolean(false)));
                vec![true_type, false_type]
            }
            _ => vec![subject_type],
        };
        let mut results = Vec::new();
        for member in subject_members {
            let mut arm_substitutions = substitutions.clone();
            if let TypeNodeKind::Named { name, arguments } = &match_expression.subject.kind {
                if arguments.is_empty() && substitutions.contains_key(&name.name) {
                    arm_substitutions.insert(name.name.clone(), member);
                }
            }
            match self.evaluate_type_match_member(
                match_expression,
                member,
                &mut arm_substitutions,
                expanding_aliases,
            ) {
                TypeEvaluationFlow::Value(type_id) => results.push(type_id),
                flow => return flow,
            }
        }
        TypeEvaluationFlow::Value(self.intern_union(results))
    }

    fn evaluate_type_match_member(
        &mut self,
        match_expression: &TypeMatchExpression,
        subject_type: usize,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> TypeEvaluationFlow {
        for arm in &match_expression.arms {
            let Some(infer_bindings) = self.match_type_pattern(
                &arm.pattern,
                subject_type,
                substitutions,
                expanding_aliases,
            ) else {
                continue;
            };
            let mut arm_substitutions = substitutions.clone();
            arm_substitutions.extend(infer_bindings);
            if let Some(guard) = &arm.guard {
                if self.evaluate_type_computation_condition(
                    guard,
                    &mut arm_substitutions,
                    expanding_aliases,
                ) != Some(true)
                {
                    continue;
                }
            }
            return match &arm.body {
                TypeMatchArmBody::Type(type_node) => self.evaluate_type_node_flow(
                    type_node,
                    &mut arm_substitutions,
                    expanding_aliases,
                ),
                TypeMatchArmBody::Block(block) => {
                    self.evaluate_type_match_block(block, &mut arm_substitutions, expanding_aliases)
                }
            };
        }
        TypeEvaluationFlow::Value(self.intern_type(StaticType::Never))
    }

    fn evaluate_type_match_block(
        &mut self,
        block: &TypeMatchBlock,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> TypeEvaluationFlow {
        let last_index = block.statements.len().saturating_sub(1);
        for (index, statement) in block.statements.iter().enumerate() {
            match statement {
                TypeMatchBlockStatement::Yield { type_node, .. } => {
                    return match self.evaluate_type_node_flow(
                        type_node,
                        substitutions,
                        expanding_aliases,
                    ) {
                        TypeEvaluationFlow::Value(type_id)
                        | TypeEvaluationFlow::Return(type_id) => TypeEvaluationFlow::Value(type_id),
                        TypeEvaluationFlow::FallsThrough => TypeEvaluationFlow::FallsThrough,
                    };
                }
                TypeMatchBlockStatement::Return { type_node, .. } => {
                    return match self.evaluate_type_node_flow(
                        type_node,
                        substitutions,
                        expanding_aliases,
                    ) {
                        TypeEvaluationFlow::Value(type_id)
                        | TypeEvaluationFlow::Return(type_id) => {
                            TypeEvaluationFlow::Return(type_id)
                        }
                        TypeEvaluationFlow::FallsThrough => TypeEvaluationFlow::FallsThrough,
                    };
                }
                TypeMatchBlockStatement::Expression {
                    type_node,
                    has_semicolon,
                    ..
                } => {
                    if index == last_index && !has_semicolon {
                        return self.evaluate_type_node_flow(
                            type_node,
                            substitutions,
                            expanding_aliases,
                        );
                    }
                }
            }
        }
        TypeEvaluationFlow::FallsThrough
    }

    fn match_type_pattern(
        &mut self,
        pattern: &TypeNode,
        subject_type: usize,
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<HashMap<String, usize>> {
        match &pattern.kind {
            TypeNodeKind::Wildcard => Some(HashMap::new()),
            TypeNodeKind::Parenthesized(inner) => {
                self.match_type_pattern(inner, subject_type, substitutions, expanding_aliases)
            }
            TypeNodeKind::Infer { name, constraint } => {
                if let Some(constraint) = constraint {
                    let constraint_type = self.static_type_for_annotation_inner(
                        constraint,
                        substitutions,
                        expanding_aliases,
                    )?;
                    if !self.static_types_compatible(constraint_type, subject_type) {
                        return None;
                    }
                }
                let mut bindings = HashMap::new();
                bindings.insert(name.name.clone(), subject_type);
                Some(bindings)
            }
            TypeNodeKind::Named { name, arguments }
                if arguments.iter().any(type_node_contains_infer) =>
            {
                self.match_generic_type_pattern(
                    &name.name,
                    arguments,
                    subject_type,
                    substitutions,
                    expanding_aliases,
                )
            }
            TypeNodeKind::Tuple(elements) => {
                let Some(
                    StaticType::Tuple(actual_elements) | StaticType::ReadonlyTuple(actual_elements),
                ) = self.types.get(subject_type).cloned()
                else {
                    return None;
                };
                self.match_tuple_type_pattern(
                    elements,
                    &actual_elements,
                    substitutions,
                    expanding_aliases,
                )
            }
            TypeNodeKind::Array(inner) => {
                let Some(StaticType::Array(actual_element)) = self.types.get(subject_type).cloned()
                else {
                    return None;
                };
                self.match_type_pattern(inner, actual_element, substitutions, expanding_aliases)
            }
            TypeNodeKind::Readonly(inner) => {
                let actual_element = match self.types.get(subject_type).cloned() {
                    Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                        element
                    }
                    _ => return None,
                };
                self.match_type_pattern(inner, actual_element, substitutions, expanding_aliases)
            }
            _ => {
                let pattern_type = self.static_type_for_annotation_inner(
                    pattern,
                    substitutions,
                    expanding_aliases,
                )?;
                self.static_types_compatible(pattern_type, subject_type)
                    .then(HashMap::new)
            }
        }
    }

    fn match_generic_type_pattern(
        &mut self,
        name: &str,
        arguments: &[TypeNode],
        subject_type: usize,
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<HashMap<String, usize>> {
        let canonical = self
            .lookup_type_binding(name)
            .and_then(|binding| binding.canonical)
            .unwrap_or_else(|| name.to_owned());
        let actual = self.types.get(subject_type).cloned()?;
        let (actual_name, actual_arguments) = match (canonical.as_str(), actual) {
            ("Promise", StaticType::Promise { value, error }) => {
                (String::from("Promise"), vec![value, error])
            }
            ("Array", StaticType::Array(element)) => (String::from("Array"), vec![element]),
            ("ReadonlyArray", StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                (String::from("ReadonlyArray"), vec![element])
            }
            (
                _,
                StaticType::GenericClass {
                    name: actual_name,
                    arguments: actual_arguments,
                }
                | StaticType::GenericInterface {
                    name: actual_name,
                    arguments: actual_arguments,
                },
            ) => (actual_name, actual_arguments),
            (_, StaticType::Class(actual_name) | StaticType::Interface(actual_name)) => {
                (actual_name, Vec::new())
            }
            _ => return None,
        };
        if canonical != actual_name && !self.interface_derives_from(&actual_name, &canonical) {
            return None;
        }
        let mut bindings = HashMap::new();
        for (index, pattern_argument) in arguments.iter().enumerate() {
            let actual_argument = *actual_arguments.get(index)?;
            let nested = self.match_type_pattern(
                pattern_argument,
                actual_argument,
                substitutions,
                expanding_aliases,
            )?;
            merge_infer_bindings(&mut bindings, nested)?;
        }
        Some(bindings)
    }

    fn match_tuple_type_pattern(
        &mut self,
        patterns: &[TypeNode],
        actual: &[usize],
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<HashMap<String, usize>> {
        let rest_index = patterns
            .iter()
            .position(|pattern| matches!(pattern.kind, TypeNodeKind::Rest(_)));
        let Some(rest_index) = rest_index else {
            if patterns.len() != actual.len() {
                return None;
            }
            let mut bindings = HashMap::new();
            for (pattern, actual) in patterns.iter().zip(actual) {
                let nested =
                    self.match_type_pattern(pattern, *actual, substitutions, expanding_aliases)?;
                merge_infer_bindings(&mut bindings, nested)?;
            }
            return Some(bindings);
        };

        if rest_index + 1 != patterns.len() || patterns.len() > actual.len() + 1 {
            return None;
        }
        let mut bindings = HashMap::new();
        for (pattern, actual) in patterns[..rest_index].iter().zip(actual) {
            let nested =
                self.match_type_pattern(pattern, *actual, substitutions, expanding_aliases)?;
            merge_infer_bindings(&mut bindings, nested)?;
        }
        let tail_start = rest_index;
        let tail = actual.get(tail_start..).unwrap_or_default().to_vec();
        let tail_type = self.intern_type(StaticType::Tuple(tail));
        let TypeNodeKind::Rest(inner) = &patterns[rest_index].kind else {
            return None;
        };
        let nested = self.match_type_pattern(inner, tail_type, substitutions, expanding_aliases)?;
        merge_infer_bindings(&mut bindings, nested)?;
        Some(bindings)
    }

    fn static_type_key_for_id(&self, type_id: usize) -> String {
        self.types.get(type_id).map_or_else(
            || "?".to_owned(),
            |static_type| self.static_type_key(static_type),
        )
    }

    fn callable_accepts_argument_count(contract: &CallableContract, count: usize) -> bool {
        let minimum = contract
            .parameters
            .iter()
            .take_while(|parameter| !parameter.optional && !parameter.is_rest)
            .count();
        let maximum = if contract
            .parameters
            .last()
            .is_some_and(|parameter| parameter.is_rest)
        {
            usize::MAX
        } else {
            contract.parameters.len()
        };
        count >= minimum && count <= maximum
    }

    fn class_type_substitutions(
        &self,
        class_name: &str,
        arguments: &[usize],
    ) -> HashMap<String, usize> {
        let mut substitutions = HashMap::new();
        let Some(info) = self.classes.get(class_name) else {
            return substitutions;
        };
        for (parameter, argument) in info.type_parameters.iter().zip(arguments) {
            substitutions.insert(parameter.name.name.clone(), *argument);
        }
        substitutions
    }

    fn generic_call_return(
        &mut self,
        contracts: &[CallableContract],
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
        base_substitutions: &HashMap<String, usize>,
    ) -> Option<usize> {
        let expanded_arguments = self.expanded_argument_types(arguments);
        let argument_count = expanded_arguments
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure);
        let mut candidates = Vec::new();
        for (index, contract) in contracts.iter().enumerate() {
            if !Self::callable_accepts_argument_count(contract, argument_count) {
                continue;
            }
            let Ok(substitutions) =
                self.call_substitutions(contract, type_arguments, arguments, base_substitutions)
            else {
                continue;
            };
            let Some(mut return_type) = contract.inferred_return_type.or_else(|| {
                contract.return_type.as_ref().and_then(|return_type| {
                    if type_node_has_unresolved_parameter(
                        return_type,
                        &contract.type_parameters,
                        &substitutions,
                    ) {
                        return None;
                    }
                    self.static_type_for_annotation_inner(
                        return_type,
                        &substitutions,
                        &mut HashSet::new(),
                    )
                })
            }) else {
                continue;
            };
            if contract.is_async
                && !matches!(
                    self.types.get(return_type),
                    Some(StaticType::Promise { .. })
                )
            {
                let error = self.intern_type(StaticType::Never);
                return_type = self.intern_type(StaticType::Promise {
                    value: return_type,
                    error,
                });
            }
            candidates.push((index, substitutions, return_type));
        }
        if candidates.is_empty() {
            return None;
        }
        let best = candidates
            .iter()
            .filter(|(candidate_index, candidate_substitutions, _)| {
                !candidates
                    .iter()
                    .any(|(other_index, other_substitutions, _)| {
                        other_index != candidate_index
                            && self.contract_more_specific(
                                &contracts[*other_index],
                                other_substitutions,
                                &contracts[*candidate_index],
                                candidate_substitutions,
                            )
                    })
            })
            .collect::<Vec<_>>();
        if best.len() != 1 {
            return None;
        }
        Some(best[0].2)
    }

    fn static_function_call_return(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
    ) -> Option<usize> {
        if !type_arguments.is_empty() {
            return None;
        }
        let type_id = self.static_type_for_expression(callee)?;
        let signatures = match self.types.get(type_id).cloned() {
            Some(StaticType::Function { signatures }) => signatures,
            Some(StaticType::Interface(_) | StaticType::GenericInterface { .. }) => {
                self.interface_function_signatures(type_id)?
            }
            _ => return None,
        };
        let mut candidates = signatures.into_iter().filter(|signature| {
            self.static_signature_call_compatibility(
                signature,
                arguments,
                usize::from(trailing_closure),
            )
            .is_some()
        });
        let candidate = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        Some(candidate.return_type)
    }

    fn static_signature_call_compatibility(
        &mut self,
        signature: &StaticFunctionSignature,
        arguments: &[CallArgument],
        trailing_closure_count: usize,
    ) -> Option<()> {
        if arguments
            .iter()
            .any(|argument| matches!(argument, CallArgument::Spread(_)))
        {
            let expanded = self.expanded_argument_types(arguments)?;
            let argument_count = expanded.len() + trailing_closure_count;
            let minimum = signature
                .parameters
                .iter()
                .take_while(|parameter| !parameter.optional && !parameter.is_rest)
                .count();
            let maximum = static_function_maximum_arity(signature);
            if argument_count < minimum || maximum.is_some_and(|maximum| argument_count > maximum) {
                return None;
            }
            for (index, actual) in expanded.into_iter().enumerate() {
                if !self
                    .static_function_parameter_accepts_type(signature, index, actual)
                    .unwrap_or(false)
                {
                    return None;
                }
            }
            return Some(());
        }
        let argument_count = arguments.len() + trailing_closure_count;
        let minimum = signature
            .parameters
            .iter()
            .take_while(|parameter| !parameter.optional && !parameter.is_rest)
            .count();
        let maximum = static_function_maximum_arity(signature);
        if argument_count < minimum || maximum.is_some_and(|maximum| argument_count > maximum) {
            return None;
        }
        for (index, argument) in arguments.iter().enumerate() {
            let CallArgument::Expression(expression) = argument else {
                return None;
            };
            let parameter = signature.parameters.get(index).or_else(|| {
                signature
                    .parameters
                    .last()
                    .filter(|parameter| parameter.is_rest)
            })?;
            let actual = self.static_type_for_expression(expression)?;
            if !self.static_types_compatible(parameter.type_id, actual)
                && !self.static_array_literal_accepts_type(parameter.type_id, expression)
            {
                return None;
            }
        }
        Some(())
    }

    fn contract_more_specific(
        &mut self,
        candidate: &CallableContract,
        candidate_substitutions: &HashMap<String, usize>,
        other: &CallableContract,
        other_substitutions: &HashMap<String, usize>,
    ) -> bool {
        let candidate_rest = candidate
            .parameters
            .last()
            .is_some_and(|parameter| parameter.is_rest);
        let other_rest = other
            .parameters
            .last()
            .is_some_and(|parameter| parameter.is_rest);
        if candidate_rest && !other_rest {
            return false;
        }
        let mut strictly_more_specific = !candidate_rest && other_rest;
        for (candidate_parameter, other_parameter) in
            candidate.parameters.iter().zip(&other.parameters)
        {
            let candidate_type = candidate_parameter
                .type_node
                .as_ref()
                .and_then(|type_node| {
                    self.static_type_for_annotation_inner(
                        type_node,
                        candidate_substitutions,
                        &mut HashSet::new(),
                    )
                });
            let other_type = other_parameter.type_node.as_ref().and_then(|type_node| {
                self.static_type_for_annotation_inner(
                    type_node,
                    other_substitutions,
                    &mut HashSet::new(),
                )
            });
            match (candidate_type, other_type) {
                (Some(candidate_type), Some(other_type)) => {
                    let candidate_accepts_other =
                        self.static_types_compatible(candidate_type, other_type);
                    let other_accepts_candidate =
                        self.static_types_compatible(other_type, candidate_type);
                    if other_accepts_candidate && !candidate_accepts_other {
                        strictly_more_specific = true;
                    } else if candidate_accepts_other && !other_accepts_candidate {
                        return false;
                    }
                }
                (Some(_), None) => strictly_more_specific = true,
                (None, Some(_)) => return false,
                (None, None) => {}
            }
        }
        let candidate_optional = candidate
            .parameters
            .iter()
            .filter(|parameter| parameter.optional)
            .count();
        let other_optional = other
            .parameters
            .iter()
            .filter(|parameter| parameter.optional)
            .count();
        if candidate_optional > other_optional {
            return false;
        }
        strictly_more_specific |= candidate_optional < other_optional;
        if candidate.type_parameters.len() > other.type_parameters.len() {
            return false;
        }
        strictly_more_specific |= candidate.type_parameters.len() < other.type_parameters.len();
        strictly_more_specific
    }

    fn call_substitutions(
        &mut self,
        contract: &CallableContract,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        base_substitutions: &HashMap<String, usize>,
    ) -> Result<HashMap<String, usize>, CallInferenceFailure> {
        let generic_names = contract
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        let explicit_names = contract
            .type_parameters
            .iter()
            .zip(type_arguments)
            .map(|(parameter, _)| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        let inference_names = generic_names
            .difference(&explicit_names)
            .cloned()
            .collect::<HashSet<_>>();
        let mut substitutions = base_substitutions.clone();
        for name in &generic_names {
            substitutions.remove(name);
        }

        for (parameter, argument) in contract.type_parameters.iter().zip(type_arguments) {
            let type_id = self
                .static_type_for_annotation_inner(argument, &substitutions, &mut HashSet::new())
                .ok_or_else(|| CallInferenceFailure::Unresolved {
                    parameter: parameter.name.name.clone(),
                })?;
            substitutions.insert(parameter.name.name.clone(), type_id);
        }

        let expanded_arguments = self.expanded_argument_types(arguments);
        self.infer_callable_arguments(
            &contract.parameters,
            arguments,
            expanded_arguments.as_deref(),
            &inference_names,
            &mut substitutions,
        )?;

        for parameter in &contract.type_parameters {
            if substitutions.contains_key(&parameter.name.name) {
                continue;
            }
            let Some(default) = &parameter.default else {
                continue;
            };
            let type_id = self
                .static_type_for_annotation_inner(default, &substitutions, &mut HashSet::new())
                .ok_or_else(|| CallInferenceFailure::Unresolved {
                    parameter: parameter.name.name.clone(),
                })?;
            substitutions.insert(parameter.name.name.clone(), type_id);
        }

        for parameter in &contract.type_parameters {
            let Some(argument) = substitutions.get(&parameter.name.name).copied() else {
                continue;
            };
            let Some(constraint) = &parameter.constraint else {
                continue;
            };
            let Some(constraint_type) = self.static_type_for_annotation_inner(
                constraint,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            if !self.static_types_compatible(constraint_type, argument) {
                return Err(CallInferenceFailure::Constraint {
                    parameter: parameter.name.name.clone(),
                    argument,
                    constraint: constraint_type,
                });
            }
        }

        let rest_index = contract
            .parameters
            .iter()
            .position(|parameter| parameter.is_rest);
        if let Some(expanded_arguments) = &expanded_arguments {
            for (index, actual) in expanded_arguments.iter().copied().enumerate() {
                let Some(parameter) = callable_parameter_for_argument(&contract.parameters, index)
                else {
                    continue;
                };
                let Some(expected) = self.resolved_expected_argument_type(
                    parameter,
                    index,
                    rest_index,
                    &substitutions,
                ) else {
                    continue;
                };
                if parameter.optional
                    && matches!(self.types.get(actual), Some(StaticType::Undefined))
                {
                    continue;
                }
                let argument_expression = (arguments.len() == expanded_arguments.len())
                    .then(|| arguments.get(index))
                    .flatten()
                    .and_then(|argument| match argument {
                        CallArgument::Expression(expression) => Some(expression),
                        CallArgument::Spread(_) => None,
                    });
                if !self.static_types_compatible(expected, actual)
                    && !argument_expression.is_some_and(|expression| {
                        self.static_array_literal_accepts_type(expected, expression)
                    })
                {
                    return Err(CallInferenceFailure::Argument {
                        index,
                        expected,
                        actual,
                    });
                }
            }
        } else {
            for (index, argument) in arguments.iter().enumerate() {
                let CallArgument::Expression(expression) = argument else {
                    continue;
                };
                let Some(parameter) = callable_parameter_for_argument(&contract.parameters, index)
                else {
                    continue;
                };
                let Some(expected) = self.resolved_expected_argument_type(
                    parameter,
                    index,
                    rest_index,
                    &substitutions,
                ) else {
                    continue;
                };
                let Some(actual) = self.static_type_for_expression(expression) else {
                    continue;
                };
                if parameter.optional
                    && matches!(self.types.get(actual), Some(StaticType::Undefined))
                {
                    continue;
                }
                if !self.static_types_compatible(expected, actual)
                    && !self.static_array_literal_accepts_type(expected, expression)
                {
                    return Err(CallInferenceFailure::Argument {
                        index,
                        expected,
                        actual,
                    });
                }
            }
        }

        Ok(substitutions)
    }

    fn infer_callable_arguments(
        &mut self,
        parameters: &[ParameterContract],
        arguments: &[CallArgument],
        expanded_arguments: Option<&[usize]>,
        generic_names: &HashSet<String>,
        substitutions: &mut HashMap<String, usize>,
    ) -> Result<(), CallInferenceFailure> {
        for (index, parameter) in parameters.iter().enumerate() {
            let Some(expected) = parameter.type_node.as_ref() else {
                continue;
            };
            if parameter.is_rest {
                if let Some(element) = rest_element_type_node(expected) {
                    if let Some(expanded) = expanded_arguments {
                        let rest = expanded.get(index..).unwrap_or_default();
                        if rest.is_empty() {
                            let never = self.intern_type(StaticType::Never);
                            self.infer_generic_type_arguments(
                                element,
                                never,
                                generic_names,
                                substitutions,
                            )?;
                        } else {
                            for actual in rest {
                                self.infer_generic_type_arguments(
                                    element,
                                    *actual,
                                    generic_names,
                                    substitutions,
                                )?;
                            }
                        }
                    } else {
                        let mut inferred = false;
                        for argument in arguments.get(index..).unwrap_or_default() {
                            match argument {
                                CallArgument::Expression(expression) => {
                                    let Some(actual) = self.static_type_for_expression(expression)
                                    else {
                                        continue;
                                    };
                                    inferred = true;
                                    self.infer_generic_type_arguments(
                                        element,
                                        actual,
                                        generic_names,
                                        substitutions,
                                    )?;
                                }
                                CallArgument::Spread(spread) => {
                                    let Some(actual) =
                                        self.static_type_for_expression(&spread.argument)
                                    else {
                                        continue;
                                    };
                                    inferred = true;
                                    self.infer_spread_argument(
                                        element,
                                        false,
                                        actual,
                                        generic_names,
                                        substitutions,
                                    )?;
                                }
                            }
                        }
                        if !inferred {
                            let never = self.intern_type(StaticType::Never);
                            self.infer_generic_type_arguments(
                                element,
                                never,
                                generic_names,
                                substitutions,
                            )?;
                        }
                    }
                    return Ok(());
                }

                let expanded_rest = expanded_arguments.map(|expanded| {
                    self.intern_type(StaticType::Tuple(
                        expanded.get(index..).unwrap_or_default().to_vec(),
                    ))
                });
                if let Some(actual) = expanded_rest.or_else(|| {
                    self.rest_arguments_static_type(arguments.get(index..).unwrap_or_default())
                }) {
                    self.infer_generic_type_arguments(
                        expected,
                        actual,
                        generic_names,
                        substitutions,
                    )?;
                } else {
                    let remaining = arguments.get(index..).unwrap_or_default();
                    for argument in remaining {
                        match argument {
                            CallArgument::Expression(expression) => {
                                let Some(actual) = self.static_type_for_expression(expression)
                                else {
                                    continue;
                                };
                                self.infer_rest_argument(
                                    expected,
                                    actual,
                                    generic_names,
                                    substitutions,
                                )?;
                            }
                            CallArgument::Spread(spread) => {
                                let Some(actual) =
                                    self.static_type_for_expression(&spread.argument)
                                else {
                                    continue;
                                };
                                self.infer_spread_argument(
                                    expected,
                                    true,
                                    actual,
                                    generic_names,
                                    substitutions,
                                )?;
                            }
                        }
                    }
                }
                return Ok(());
            }
            let Some(argument) = arguments.get(index) else {
                continue;
            };
            if let Some(actual) = expanded_arguments.and_then(|expanded| expanded.get(index)) {
                self.infer_generic_type_arguments(expected, *actual, generic_names, substitutions)?;
                continue;
            }
            match argument {
                CallArgument::Expression(expression) => {
                    let Some(actual) = self.static_type_for_expression(expression) else {
                        continue;
                    };
                    self.infer_generic_type_arguments(
                        expected,
                        actual,
                        generic_names,
                        substitutions,
                    )?;
                }
                CallArgument::Spread(spread) => {
                    let Some(actual) = self.static_type_for_expression(&spread.argument) else {
                        continue;
                    };
                    self.infer_spread_argument(
                        expected,
                        false,
                        actual,
                        generic_names,
                        substitutions,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn expanded_argument_types(&mut self, arguments: &[CallArgument]) -> Option<Vec<usize>> {
        let mut expanded = Vec::new();
        for argument in arguments {
            match argument {
                CallArgument::Expression(expression) => {
                    expanded.push(self.static_type_for_expression(expression)?);
                }
                CallArgument::Spread(spread) => match self.spread_expansion(spread) {
                    SpreadExpansion::Exact(elements) => expanded.extend(elements),
                    SpreadExpansion::Sequence(_)
                    | SpreadExpansion::Unknown
                    | SpreadExpansion::Invalid(_) => return None,
                },
            }
        }
        Some(expanded)
    }

    fn has_non_exact_spread(&mut self, arguments: &[CallArgument]) -> bool {
        arguments.iter().any(|argument| match argument {
            CallArgument::Spread(spread) => {
                !matches!(self.spread_expansion(spread), SpreadExpansion::Exact(_))
            }
            CallArgument::Expression(_) => false,
        })
    }

    fn spread_expansion(&mut self, spread: &SpreadElement) -> SpreadExpansion {
        if let ExpressionKind::ArrayLiteral(elements) = &spread.argument.kind {
            return self.array_literal_spread_expansion(elements);
        }
        let Some(type_id) = self.static_type_for_expression(&spread.argument) else {
            return SpreadExpansion::Unknown;
        };
        self.spread_expansion_for_type(type_id, &mut HashSet::new())
    }

    fn array_literal_spread_expansion(&mut self, elements: &[ArrayElement]) -> SpreadExpansion {
        let mut exact = Vec::new();
        let mut sequence = Vec::new();
        for element in elements {
            match element {
                ArrayElement::Expression(expression) => {
                    let Some(type_id) = self.static_type_for_expression(expression) else {
                        return SpreadExpansion::Unknown;
                    };
                    exact.push(type_id);
                }
                ArrayElement::Spread(spread) => match self.spread_expansion(spread) {
                    SpreadExpansion::Exact(types) => exact.extend(types),
                    SpreadExpansion::Sequence(element) => {
                        sequence.append(&mut exact);
                        sequence.push(element);
                    }
                    SpreadExpansion::Unknown => return SpreadExpansion::Unknown,
                    SpreadExpansion::Invalid(type_id) => {
                        return SpreadExpansion::Invalid(type_id);
                    }
                },
                ArrayElement::Hole => return SpreadExpansion::Unknown,
            }
        }
        if sequence.is_empty() {
            SpreadExpansion::Exact(exact)
        } else {
            sequence.extend(exact);
            SpreadExpansion::Sequence(self.intern_union(sequence))
        }
    }

    fn spread_expansion_for_type(
        &mut self,
        type_id: usize,
        visited: &mut HashSet<usize>,
    ) -> SpreadExpansion {
        if !visited.insert(type_id) {
            return SpreadExpansion::Unknown;
        }
        let result = match self.types.get(type_id).cloned() {
            Some(StaticType::Unknown) | None => SpreadExpansion::Unknown,
            Some(StaticType::Never) => SpreadExpansion::Exact(Vec::new()),
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                SpreadExpansion::Exact(elements)
            }
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                SpreadExpansion::Sequence(element)
            }
            Some(StaticType::String | StaticType::Literal(StaticLiteral::String(_))) => {
                SpreadExpansion::Sequence(self.intern_type(StaticType::String))
            }
            Some(StaticType::Union(members)) => {
                let mut expansion = None;
                for member in members {
                    let next = self.spread_expansion_for_type(member, visited);
                    expansion = Some(match expansion {
                        Some(previous) => self.combine_spread_expansions(previous, next),
                        None => next,
                    });
                }
                expansion.unwrap_or(SpreadExpansion::Unknown)
            }
            Some(
                StaticType::Interface(_)
                | StaticType::GenericInterface { .. }
                | StaticType::Class(_)
                | StaticType::GenericClass { .. },
            ) => match self.iteration_source_element(type_id, &mut HashSet::new()) {
                Some(IterationElement {
                    element_type,
                    semantics: IterationSemantics::Sync,
                    ..
                }) => SpreadExpansion::Sequence(element_type),
                Some(_) | None => SpreadExpansion::Invalid(type_id),
            },
            Some(_) => SpreadExpansion::Invalid(type_id),
        };
        visited.remove(&type_id);
        result
    }

    fn combine_spread_expansions(
        &mut self,
        left: SpreadExpansion,
        right: SpreadExpansion,
    ) -> SpreadExpansion {
        match (left, right) {
            (SpreadExpansion::Unknown, _) | (_, SpreadExpansion::Unknown) => {
                SpreadExpansion::Unknown
            }
            (SpreadExpansion::Invalid(type_id), _) | (_, SpreadExpansion::Invalid(type_id)) => {
                SpreadExpansion::Invalid(type_id)
            }
            (SpreadExpansion::Exact(left), SpreadExpansion::Exact(right))
                if left.len() == right.len() =>
            {
                SpreadExpansion::Exact(
                    left.into_iter()
                        .zip(right)
                        .map(|(left, right)| self.intern_union([left, right]))
                        .collect(),
                )
            }
            (SpreadExpansion::Exact(left), SpreadExpansion::Exact(right)) => {
                let mut members = left;
                members.extend(right);
                SpreadExpansion::Sequence(self.intern_union(members))
            }
            (SpreadExpansion::Exact(left), SpreadExpansion::Sequence(right)) => {
                let mut members = left;
                members.push(right);
                SpreadExpansion::Sequence(self.intern_union(members))
            }
            (SpreadExpansion::Sequence(left), SpreadExpansion::Exact(right)) => {
                let mut members = right;
                members.push(left);
                SpreadExpansion::Sequence(self.intern_union(members))
            }
            (SpreadExpansion::Sequence(left), SpreadExpansion::Sequence(right)) => {
                SpreadExpansion::Sequence(self.intern_union([left, right]))
            }
        }
    }

    fn check_spread_operand(&mut self, spread: &SpreadElement) {
        let SpreadExpansion::Invalid(type_id) = self.spread_expansion(spread) else {
            return;
        };
        if !self
            .reported_call_errors
            .insert((spread.span.start, spread.span.end, "spread-type"))
        {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            spread.span,
            "spread-type",
            format!(
                "cannot spread `{}`; a spread operand must be an array, tuple, or iterable",
                self.display_static_type(type_id)
            ),
        ));
    }

    fn resolved_expected_argument_type(
        &mut self,
        parameter: &ParameterContract,
        index: usize,
        rest_index: Option<usize>,
        substitutions: &HashMap<String, usize>,
    ) -> Option<usize> {
        let expected = parameter.type_node.as_ref()?;
        let expected = if parameter.is_rest {
            rest_element_type_node(expected).unwrap_or(expected)
        } else {
            expected
        };
        let expected =
            self.static_type_for_annotation_inner(expected, substitutions, &mut HashSet::new())?;
        if !parameter.is_rest {
            return Some(expected);
        }
        Some(match self.types.get(expected).cloned() {
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => elements
                .get(index.saturating_sub(rest_index.unwrap_or(index)))
                .copied()
                .unwrap_or(expected),
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => element,
            _ => expected,
        })
    }

    fn check_callable_sequence_spread_against_rest(
        &mut self,
        label: &str,
        contracts: &[CallableContract],
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        substitutions: &HashMap<String, usize>,
    ) {
        let Some((index, spread)) =
            arguments
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, argument)| match argument {
                    CallArgument::Spread(spread) => Some((index, spread)),
                    CallArgument::Expression(_) => None,
                })
        else {
            return;
        };
        if index + 1 != arguments.len() {
            return;
        }
        let SpreadExpansion::Sequence(actual) = self.spread_expansion(spread) else {
            return;
        };
        let mut has_rest = false;
        let mut unknown = false;
        for contract in contracts {
            let mut contract_substitutions = substitutions.clone();
            for (parameter, type_argument) in contract.type_parameters.iter().zip(type_arguments) {
                let Some(type_id) = self.static_type_for_annotation(type_argument) else {
                    unknown = true;
                    continue;
                };
                contract_substitutions.insert(parameter.name.name.clone(), type_id);
            }
            let Some(rest_index) = contract
                .parameters
                .iter()
                .position(|parameter| parameter.is_rest)
            else {
                continue;
            };
            if index < rest_index {
                continue;
            }
            has_rest = true;
            let Some(parameter) = contract.parameters.get(rest_index) else {
                continue;
            };
            let Some(expected) = self.resolved_expected_argument_type(
                parameter,
                index,
                Some(rest_index),
                &contract_substitutions,
            ) else {
                unknown = true;
                continue;
            };
            if self.static_types_compatible(expected, actual) {
                return;
            }
        }
        if !has_rest || unknown {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            spread.span,
            "argument-type",
            format!("spread argument does not match the rest parameter of `{label}`"),
        ));
    }

    fn rest_arguments_static_type(&mut self, arguments: &[CallArgument]) -> Option<usize> {
        let mut elements = Vec::new();
        for (index, argument) in arguments.iter().enumerate() {
            match argument {
                CallArgument::Expression(expression) => {
                    elements.push(self.static_type_for_expression(expression)?);
                }
                CallArgument::Spread(spread) => {
                    let actual = self.static_type_for_expression(&spread.argument)?;
                    match self.types.get(actual).cloned() {
                        Some(StaticType::Tuple(members) | StaticType::ReadonlyTuple(members)) => {
                            elements.extend(members);
                        }
                        Some(StaticType::Array(element) | StaticType::ReadonlyArray(element))
                            if arguments.len() == index + 1 =>
                        {
                            return Some(self.intern_type(StaticType::Array(element)));
                        }
                        _ => return None,
                    }
                }
            }
        }
        Some(self.intern_type(StaticType::Tuple(elements)))
    }

    fn infer_generic_type_arguments(
        &mut self,
        expected: &TypeNode,
        actual: usize,
        generic_names: &HashSet<String>,
        substitutions: &mut HashMap<String, usize>,
    ) -> Result<(), CallInferenceFailure> {
        let actual = self.widen_literal_type(actual);
        if let TypeNodeKind::Named { name, arguments } = &expected.kind {
            if arguments.is_empty() && generic_names.contains(&name.name) {
                return self.unify_type_argument(&name.name, actual, substitutions);
            }
        }
        if let Some(StaticType::Union(members)) = self.types.get(actual).cloned() {
            for member in members {
                self.infer_generic_type_arguments(expected, member, generic_names, substitutions)?;
            }
            return Ok(());
        }
        match &expected.kind {
            TypeNodeKind::Named { arguments, .. } if arguments.is_empty() => Ok(()),
            TypeNodeKind::Named { name, arguments }
                if matches!(name.name.as_str(), "Array" | "ReadonlyArray")
                    && arguments.len() == 1 =>
            {
                let Some(actual) = self.inferred_array_element_type(actual) else {
                    return Ok(());
                };
                self.infer_generic_type_arguments(
                    &arguments[0],
                    actual,
                    generic_names,
                    substitutions,
                )
            }
            TypeNodeKind::Named { name, arguments }
                if name.name == "Promise" && !arguments.is_empty() =>
            {
                let Some(StaticType::Promise { value, error }) = self.types.get(actual).cloned()
                else {
                    return Ok(());
                };
                self.infer_generic_type_arguments(
                    &arguments[0],
                    value,
                    generic_names,
                    substitutions,
                )?;
                if let Some(error_type) = arguments.get(1) {
                    self.infer_generic_type_arguments(
                        error_type,
                        error,
                        generic_names,
                        substitutions,
                    )?;
                }
                Ok(())
            }
            TypeNodeKind::Named { name, arguments }
                if self.classes.contains_key(&name.name)
                    || self.interfaces.contains_key(&name.name) =>
            {
                let Some(actual_arguments) = self.inferred_named_type_arguments(actual, &name.name)
                else {
                    return Ok(());
                };
                for (expected, actual) in arguments.iter().zip(actual_arguments) {
                    self.infer_generic_type_arguments(
                        expected,
                        actual,
                        generic_names,
                        substitutions,
                    )?;
                }
                Ok(())
            }
            TypeNodeKind::Array(inner) => {
                let Some(actual) = self.inferred_array_element_type(actual) else {
                    return Ok(());
                };
                self.infer_generic_type_arguments(inner, actual, generic_names, substitutions)
            }
            TypeNodeKind::Readonly(inner) | TypeNodeKind::Optional(inner) => {
                self.infer_generic_type_arguments(inner, actual, generic_names, substitutions)
            }
            TypeNodeKind::Tuple(elements) => {
                let Some(StaticType::Tuple(actual) | StaticType::ReadonlyTuple(actual)) =
                    self.types.get(actual).cloned()
                else {
                    return Ok(());
                };
                let rest_index = elements
                    .iter()
                    .position(|element| matches!(element.kind, TypeNodeKind::Rest(_)));
                let fixed_count = rest_index.unwrap_or(elements.len());
                if rest_index.is_none() && elements.len() != actual.len() {
                    return Ok(());
                }
                for (expected, actual) in elements
                    .iter()
                    .take(fixed_count)
                    .zip(actual.iter().copied())
                {
                    self.infer_generic_type_arguments(
                        expected,
                        actual,
                        generic_names,
                        substitutions,
                    )?;
                }
                if let Some(rest_index) = rest_index {
                    let TypeNodeKind::Rest(inner) = &elements[rest_index].kind else {
                        return Ok(());
                    };
                    for actual in actual.iter().skip(rest_index).copied() {
                        self.infer_generic_type_arguments(
                            inner,
                            actual,
                            generic_names,
                            substitutions,
                        )?;
                    }
                }
                Ok(())
            }
            TypeNodeKind::Function(function) => {
                let Some(StaticType::Function { signatures }) = self.types.get(actual).cloned()
                else {
                    return Ok(());
                };
                for signature in signatures {
                    for (index, expected_parameter) in function.parameters.iter().enumerate() {
                        let Some(actual_parameter) = signature.parameters.get(index) else {
                            continue;
                        };
                        self.infer_generic_type_arguments(
                            &expected_parameter.type_node,
                            actual_parameter.type_id,
                            generic_names,
                            substitutions,
                        )?;
                    }
                    self.infer_generic_type_arguments(
                        &function.type_node,
                        signature.return_type,
                        generic_names,
                        substitutions,
                    )?;
                }
                Ok(())
            }
            TypeNodeKind::Parenthesized(inner)
            | TypeNodeKind::NamedTupleElement {
                type_node: inner, ..
            } => self.infer_generic_type_arguments(inner, actual, generic_names, substitutions),
            _ => Ok(()),
        }
    }

    fn inferred_array_element_type(&mut self, actual: usize) -> Option<usize> {
        match self.types.get(actual).cloned() {
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => Some(element),
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                Some(if elements.is_empty() {
                    self.intern_type(StaticType::Never)
                } else {
                    self.intern_union(elements)
                })
            }
            _ => None,
        }
    }

    fn infer_rest_argument(
        &mut self,
        expected: &TypeNode,
        actual: usize,
        generic_names: &HashSet<String>,
        substitutions: &mut HashMap<String, usize>,
    ) -> Result<(), CallInferenceFailure> {
        let expected = rest_element_type_node(expected).unwrap_or(expected);
        self.infer_generic_type_arguments(expected, actual, generic_names, substitutions)
    }

    fn infer_spread_argument(
        &mut self,
        expected: &TypeNode,
        is_rest: bool,
        actual: usize,
        generic_names: &HashSet<String>,
        substitutions: &mut HashMap<String, usize>,
    ) -> Result<(), CallInferenceFailure> {
        let expected = if is_rest {
            rest_element_type_node(expected).unwrap_or(expected)
        } else {
            expected
        };
        match self.types.get(actual).cloned() {
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                for element in elements {
                    self.infer_generic_type_arguments(
                        expected,
                        element,
                        generic_names,
                        substitutions,
                    )?;
                }
            }
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                self.infer_generic_type_arguments(expected, element, generic_names, substitutions)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn unify_type_argument(
        &mut self,
        name: &str,
        actual: usize,
        substitutions: &mut HashMap<String, usize>,
    ) -> Result<(), CallInferenceFailure> {
        let Some(existing) = substitutions.get(name).copied() else {
            substitutions.insert(name.to_owned(), actual);
            return Ok(());
        };
        if existing == actual {
            return Ok(());
        }
        let Some(common) = self.common_type_for_values(&[existing, actual]) else {
            return Err(CallInferenceFailure::Conflict {
                parameter: name.to_owned(),
                first: existing,
                second: actual,
            });
        };
        substitutions.insert(name.to_owned(), common);
        Ok(())
    }

    fn constructor_call_type(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
    ) -> Option<usize> {
        let Some(identifier) = direct_identifier(callee) else {
            return self.constructor_value_call_type(
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            );
        };
        let Some(class_name) = self.value_class_name(&identifier.name) else {
            return self.constructor_value_call_type(
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            );
        };
        self.class_constructor_result_type(&class_name, type_arguments, arguments, trailing_closure)
    }

    fn class_constructor_result_type(
        &mut self,
        class_name: &str,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
    ) -> Option<usize> {
        if !self.classes.contains_key(class_name) {
            return Some(self.intern_type(StaticType::Class(class_name.to_owned())));
        }

        if class_name == "Promise" {
            let value = type_arguments
                .first()
                .and_then(|argument| self.static_type_for_annotation(argument))
                .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
            let error = type_arguments
                .get(1)
                .and_then(|argument| self.static_type_for_annotation(argument))
                .unwrap_or_else(|| self.intern_type(StaticType::Never));
            return Some(self.intern_type(StaticType::Promise { value, error }));
        }

        let (parameters, constructors) = self
            .classes
            .get(class_name)
            .map(|info| (info.type_parameters.clone(), info.constructors.clone()))
            .unwrap_or_default();
        if parameters.is_empty() {
            return Some(self.intern_type(StaticType::Class(class_name.to_owned())));
        }

        let expanded_arguments = self.expanded_argument_types(arguments);
        let argument_count = expanded_arguments
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure);
        let mut candidates = Vec::new();
        for constructor in &constructors {
            if !Self::callable_accepts_argument_count(constructor, argument_count) {
                continue;
            }
            let mut inference_parameters = parameters.clone();
            for parameter in &constructor.type_parameters {
                if inference_parameters
                    .iter()
                    .any(|candidate| candidate.name.name == parameter.name.name)
                {
                    continue;
                }
                inference_parameters.push(parameter.clone());
            }
            let mut inference_contract = constructor.clone();
            inference_contract.type_parameters = inference_parameters.clone();
            let Ok(substitutions) = self.call_substitutions(
                &inference_contract,
                type_arguments,
                arguments,
                &HashMap::new(),
            ) else {
                continue;
            };
            if inference_parameters
                .iter()
                .all(|parameter| substitutions.contains_key(&parameter.name.name))
            {
                candidates.push(substitutions);
            }
        }

        let substitutions = candidates.into_iter().next().or_else(|| {
            let mut substitutions = HashMap::new();
            for (parameter, argument) in parameters.iter().zip(type_arguments) {
                let type_id = self.static_type_for_annotation(argument)?;
                substitutions.insert(parameter.name.name.clone(), type_id);
            }
            for parameter in &parameters {
                if substitutions.contains_key(&parameter.name.name) {
                    continue;
                }
                let default = parameter.default.as_ref()?;
                let type_id = self.static_type_for_annotation(default)?;
                substitutions.insert(parameter.name.name.clone(), type_id);
            }
            Some(substitutions)
        });
        let substitutions = substitutions?;
        let arguments = parameters
            .iter()
            .map(|parameter| substitutions.get(&parameter.name.name).copied())
            .collect::<Option<Vec<_>>>()?;
        Some(self.intern_type(StaticType::GenericClass {
            name: class_name.to_owned(),
            arguments,
        }))
    }

    fn constructor_value_call_type(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
    ) -> Option<usize> {
        let type_id = self.static_type_for_expression(callee)?;
        if let Some(owner) = self.constructor_owner_for_static_type(type_id) {
            if self.classes.contains_key(&owner) {
                return self.class_constructor_result_type(
                    &owner,
                    type_arguments,
                    arguments,
                    trailing_closure,
                );
            }
        }
        let signatures = match self.types.get(type_id).cloned() {
            Some(StaticType::Function { signatures }) => signatures,
            Some(StaticType::Interface(_) | StaticType::GenericInterface { .. }) => {
                self.interface_construct_signatures(type_id)?
            }
            _ => return None,
        };
        let mut candidates = signatures.into_iter().filter(|signature| {
            signature.is_construct
                && self
                    .static_signature_call_compatibility(
                        signature,
                        arguments,
                        usize::from(trailing_closure),
                    )
                    .is_some()
        });
        let candidate = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        Some(candidate.return_type)
    }

    fn match_expression_type(
        &mut self,
        match_expression: &MatchExpression,
        report_missing: bool,
    ) -> Option<usize> {
        let cache_key = (match_expression.span.start, match_expression.span.end);
        let info = self
            .match_value_cache
            .get(&cache_key)
            .cloned()
            .unwrap_or_else(|| {
                let mut info = MatchValueInfo {
                    exits: !match_expression.arms.is_empty(),
                    ..MatchValueInfo::default()
                };
                let arms = match_expression.arms.clone();
                for arm in &arms {
                    let arm_info = self.match_arm_value_info(arm);
                    info.values.extend(arm_info.values);
                    info.exits &= arm_info.exits;
                    info.missing |= arm_info.missing;
                    info.unknown |= arm_info.unknown;
                    if info.missing_span.is_none() {
                        info.missing_span = arm_info.missing_span;
                    }
                }
                info
            });

        if info.missing {
            if report_missing {
                self.report_match_missing_value(&info);
            }
            return None;
        }
        if info.values.is_empty() {
            if info.exits {
                return Some(self.intern_type(StaticType::Never));
            }
            return Some(self.intern_type(StaticType::Void));
        }
        if let Some(common) = self.common_type_for_values(&info.values) {
            return Some(common);
        }
        if report_missing && self.reported_match_result_errors.insert(cache_key) {
            self.diagnostics.push(Diagnostic::error_with_code(
                match_expression.span,
                "match-result-type",
                "match arms do not share a unique common type; add an explicit result type annotation",
            ));
        }
        None
    }

    fn static_type_for_type_query(&mut self, query: &TypeQuery) -> Option<usize> {
        let name = match &query.operand {
            TypeQueryOperand::EntityName(name) => name,
            TypeQueryOperand::Import(source) => {
                let parts = self.import_type_query_namespace(source)?;
                return self.namespace_object_type(&parts);
            }
        };
        let first = name.segments.first()?;
        if name.segments.len() == 1 {
            if self.classes.contains_key(&first.name) {
                return Some(self.constructor_static_type(&first.name));
            }
            if let Some(binding) = self.lookup(&first.name) {
                if let Some(type_id) = binding.type_id {
                    return Some(type_id);
                }
                if binding.kind == BindingKind::Class {
                    return Some(self.constructor_static_type(&first.name));
                }
            }
            if self.function_value_static_type(&first.name).is_some() {
                return self.function_value_static_type(&first.name);
            }
            return Some(self.intern_type(StaticType::Unknown));
        }

        let qualified = name
            .segments
            .iter()
            .map(|segment| segment.name.as_str())
            .collect::<Vec<_>>()
            .join(".");
        if self.classes.contains_key(&qualified) {
            return Some(self.constructor_static_type(&qualified));
        }
        if let [namespace, member] = name.segments.as_slice() {
            let member = self
                .namespace_members
                .get(&namespace.name)
                .and_then(|members| members.get(&member.name));
            if member.is_some_and(|member| member.kind == BindingKind::Class) {
                return Some(self.constructor_static_type(&qualified));
            }
        }
        Some(self.intern_type(StaticType::Object))
    }

    fn import_type_query_namespace(&self, source: &StringLiteral) -> Option<Vec<String>> {
        let namespace = self
            .import_type_query_names
            .iter()
            .find(|(path, _)| {
                std::path::Path::new(path)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    == Some(source.value.rsplit('/').next().unwrap_or(&source.value))
            })
            .map(|(_, namespace)| namespace.clone())?;
        Some(namespace.split('.').map(str::to_owned).collect())
    }

    fn constructor_static_type(&mut self, class_name: &str) -> usize {
        let instance_type = self.class_instance_type_id(class_name);
        let constructors = self
            .classes
            .get(class_name)
            .map(|info| info.constructors.clone())
            .unwrap_or_default();
        let signatures = if constructors.is_empty() {
            vec![StaticFunctionSignature {
                parameters: Vec::new(),
                return_type: instance_type,
                is_construct: true,
                constructor_owner: Some(class_name.to_owned()),
            }]
        } else {
            constructors
                .iter()
                .map(|constructor| {
                    let mut signature = self.static_function_signature_for_contract(constructor);
                    signature.return_type = instance_type;
                    signature.is_construct = true;
                    signature.constructor_owner = Some(class_name.to_owned());
                    signature
                })
                .collect()
        };
        self.intern_type(StaticType::Function { signatures })
    }

    fn compute_standard_type_utility_type(
        &mut self,
        utility: &'static str,
        arguments: &[TypeNode],
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        match utility {
            "Awaited" | "AwaitedError" => {
                let source_type = arguments
                    .first()
                    .and_then(|argument| {
                        self.static_type_for_annotation_inner(
                            argument,
                            substitutions,
                            expanding_aliases,
                        )
                    })
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                self.compute_awaited_standard_type(
                    source_type,
                    utility == "AwaitedError",
                    &mut HashSet::new(),
                )
            }
            "Constructor" | "InstanceType" | "ConstructorParameters" => {
                let constructor_type = arguments
                    .first()
                    .and_then(|argument| {
                        self.static_type_for_annotation_inner(
                            argument,
                            substitutions,
                            expanding_aliases,
                        )
                    })
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                let parameter_type = if utility == "Constructor" {
                    arguments.get(1).map(|argument| {
                        self.static_type_for_annotation_inner(
                            argument,
                            substitutions,
                            expanding_aliases,
                        )
                        .unwrap_or_else(|| self.intern_type(StaticType::Unknown))
                    })
                } else {
                    None
                };
                self.compute_constructor_utility_type(utility, constructor_type, parameter_type)
            }
            _ => None,
        }
    }

    fn constructor_utility_signatures(
        &mut self,
        constructor_type: usize,
    ) -> Option<Vec<StaticFunctionSignature>> {
        let static_type = self.types.get(constructor_type)?.clone();
        let signatures = match static_type {
            StaticType::Function { signatures } => signatures
                .into_iter()
                .filter(|signature| signature.is_construct)
                .collect(),
            StaticType::Interface(_) | StaticType::GenericInterface { .. } => {
                self.interface_construct_signatures(constructor_type)?
            }
            _ => return None,
        };
        (!signatures.is_empty()).then_some(signatures)
    }

    fn constructor_parameter_tuple_variants(
        &mut self,
        signature: &StaticFunctionSignature,
    ) -> Vec<usize> {
        if let Some((rest, prefix)) = signature
            .parameters
            .split_last()
            .filter(|(parameter, _)| parameter.is_rest)
        {
            if let Some(forms) = self.constructor_parameter_forms(rest.type_id) {
                let mut variants = Vec::new();
                for form in forms {
                    let mut parameters = prefix.to_vec();
                    parameters.extend(form);
                    if parameters.last().is_some_and(|parameter| parameter.is_rest) {
                        let elements = parameters
                            .iter()
                            .map(|parameter| match self.types.get(parameter.type_id) {
                                Some(
                                    StaticType::Array(element) | StaticType::ReadonlyArray(element),
                                ) => *element,
                                _ => parameter.type_id,
                            })
                            .collect::<Vec<_>>();
                        let element = self.intern_union(elements);
                        variants.push(self.intern_type(StaticType::Array(element)));
                    } else {
                        variants.push(
                            self.intern_type(StaticType::Tuple(
                                parameters
                                    .into_iter()
                                    .map(|parameter| parameter.type_id)
                                    .collect(),
                            )),
                        );
                    }
                }
                if !variants.is_empty() {
                    return variants;
                }
            }
            let elements = signature
                .parameters
                .iter()
                .map(|parameter| match self.types.get(parameter.type_id) {
                    Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                        *element
                    }
                    _ => parameter.type_id,
                })
                .collect::<Vec<_>>();
            let element = self.intern_union(elements);
            return vec![self.intern_type(StaticType::Array(element))];
        }

        let mut arity = signature.parameters.len();
        let mut variants = vec![self.intern_type(StaticType::Tuple(
            signature
                .parameters
                .iter()
                .map(|parameter| parameter.type_id)
                .collect(),
        ))];
        while arity > 0 && signature.parameters[arity - 1].optional {
            arity -= 1;
            variants.push(
                self.intern_type(StaticType::Tuple(
                    signature
                        .parameters
                        .iter()
                        .take(arity)
                        .map(|parameter| parameter.type_id)
                        .collect(),
                )),
            );
        }
        variants
    }

    fn constructor_parameter_forms(
        &mut self,
        parameter_type: usize,
    ) -> Option<Vec<Vec<StaticFunctionParameter>>> {
        match self.types.get(parameter_type)?.clone() {
            StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements) => {
                Some(vec![elements
                    .into_iter()
                    .map(|type_id| StaticFunctionParameter {
                        type_id,
                        optional: false,
                        is_rest: false,
                    })
                    .collect()])
            }
            StaticType::Array(element) | StaticType::ReadonlyArray(element) => {
                Some(vec![vec![StaticFunctionParameter {
                    type_id: element,
                    optional: false,
                    is_rest: true,
                }]])
            }
            StaticType::Union(members) => {
                let mut forms = Vec::new();
                for member in members {
                    forms.extend(self.constructor_parameter_forms(member)?);
                }
                (!forms.is_empty()).then_some(forms)
            }
            StaticType::Unknown => None,
            _ => None,
        }
    }

    fn is_unknown_array_type(&self, type_id: usize) -> bool {
        match self.types.get(type_id) {
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                matches!(self.types.get(*element), Some(StaticType::Unknown))
            }
            _ => false,
        }
    }

    fn compute_constructor_utility_type(
        &mut self,
        utility: &str,
        constructor_type: usize,
        parameter_type: Option<usize>,
    ) -> Option<usize> {
        let Some(construct_signatures) = self.constructor_utility_signatures(constructor_type)
        else {
            return Some(self.intern_type(StaticType::Unknown));
        };
        match utility {
            "InstanceType" => Some(
                self.intern_union(
                    construct_signatures
                        .into_iter()
                        .map(|signature| signature.return_type),
                ),
            ),
            "ConstructorParameters" => {
                let tuples = construct_signatures
                    .iter()
                    .flat_map(|signature| self.constructor_parameter_tuple_variants(signature))
                    .collect::<Vec<_>>();
                Some(self.intern_union(tuples))
            }
            "Constructor" => {
                let Some(parameter_type) = parameter_type else {
                    return Some(self.intern_type(StaticType::Function {
                        signatures: construct_signatures,
                    }));
                };
                if self.is_unknown_array_type(parameter_type) {
                    return Some(self.intern_type(StaticType::Function {
                        signatures: construct_signatures,
                    }));
                }
                let Some(parameter_forms) = self.constructor_parameter_forms(parameter_type) else {
                    return Some(self.intern_type(StaticType::Unknown));
                };
                let return_type = self.intern_union(
                    construct_signatures
                        .iter()
                        .map(|signature| signature.return_type),
                );
                let constructor_owner = construct_signatures
                    .first()
                    .and_then(|signature| signature.constructor_owner.clone())
                    .filter(|owner| {
                        construct_signatures
                            .iter()
                            .all(|signature| signature.constructor_owner.as_deref() == Some(owner))
                    });
                Some(
                    self.intern_type(StaticType::Function {
                        signatures: parameter_forms
                            .into_iter()
                            .map(|parameters| StaticFunctionSignature {
                                parameters,
                                return_type,
                                is_construct: true,
                                constructor_owner: constructor_owner.clone(),
                            })
                            .collect(),
                    }),
                )
            }
            _ => None,
        }
    }

    fn common_type_for_values(&mut self, values: &[usize]) -> Option<usize> {
        let mut candidates = Vec::new();
        let mut saw_value = false;
        for value in values {
            if matches!(self.types.get(*value), Some(StaticType::Never)) {
                continue;
            }
            saw_value = true;
            let value = self.widen_literal_type(*value);
            if !candidates.contains(&value) {
                candidates.push(value);
            }
        }
        if candidates.is_empty() {
            return saw_value.then(|| self.intern_type(StaticType::Never));
        }
        if candidates.len() == 1 {
            return candidates.first().copied();
        }
        if candidates.iter().any(|candidate| {
            matches!(
                self.types.get(*candidate),
                Some(StaticType::Unknown | StaticType::Object)
            )
        }) {
            return None;
        }
        let common = candidates
            .iter()
            .copied()
            .filter(|candidate| {
                candidates
                    .iter()
                    .all(|value| self.static_types_compatible(*candidate, *value))
            })
            .collect::<Vec<_>>();
        let minimal = common
            .iter()
            .copied()
            .filter(|candidate| {
                !common.iter().any(|other| {
                    other != candidate
                        && self.static_types_compatible(*other, *candidate)
                        && !self.static_types_compatible(*candidate, *other)
                })
            })
            .collect::<Vec<_>>();
        (minimal.len() == 1).then(|| minimal[0])
    }

    fn match_arm_value_info(&mut self, arm: &MatchArm) -> MatchValueInfo {
        match &arm.body {
            MatchArmBody::Expression(expression) => {
                if let Some(type_id) = self.static_type_for_expression(expression) {
                    MatchValueInfo {
                        values: vec![type_id],
                        ..MatchValueInfo::default()
                    }
                } else {
                    MatchValueInfo {
                        unknown: true,
                        ..MatchValueInfo::default()
                    }
                }
            }
            MatchArmBody::Block(block) => self.match_block_value_info(&block.statements),
        }
    }

    fn match_block_value_info(&mut self, statements: &[Statement]) -> MatchValueInfo {
        let mut info = MatchValueInfo::default();
        for (index, statement) in statements.iter().enumerate() {
            match &statement.kind {
                StatementKind::Return(_) => {
                    info.exits = true;
                    return info;
                }
                StatementKind::Expression(expression_statement) => {
                    if let ExpressionKind::Yield(yield_expression) =
                        &expression_statement.expression.kind
                    {
                        if let Some(argument) = &yield_expression.argument {
                            match self.static_type_for_expression(argument) {
                                Some(type_id) => info.values.push(type_id),
                                None => info.unknown = true,
                            }
                        } else {
                            let undefined = self.intern_type(StaticType::Undefined);
                            info.values.push(undefined);
                        }
                        return info;
                    }
                    if index + 1 == statements.len() && !expression_statement.has_semicolon {
                        match self.static_type_for_expression(&expression_statement.expression) {
                            Some(type_id) => info.values.push(type_id),
                            None => info.unknown = true,
                        }
                        return info;
                    }
                }
                StatementKind::Block(block) => {
                    let nested = self.match_block_value_info(&block.statements);
                    if merge_match_value_info(&mut info, nested) {
                        return info;
                    }
                }
                StatementKind::If(if_statement) => {
                    let then_info = self.match_statement_value_info(&if_statement.then_branch);
                    let else_info = if_statement.else_branch.as_deref().map_or_else(
                        || MatchValueInfo {
                            missing: true,
                            missing_span: Some(if_statement.span),
                            ..MatchValueInfo::default()
                        },
                        |else_branch| self.match_statement_value_info(else_branch),
                    );
                    let then_complete = then_info.exits || !then_info.values.is_empty();
                    let else_complete = else_info.exits || !else_info.values.is_empty();
                    let combined = MatchValueInfo {
                        values: then_info
                            .values
                            .into_iter()
                            .chain(else_info.values)
                            .collect(),
                        exits: then_info.exits && else_info.exits,
                        missing: then_info.missing || else_info.missing,
                        unknown: then_info.unknown || else_info.unknown,
                        missing_span: then_info
                            .missing_span
                            .or(else_info.missing_span)
                            .or(Some(if_statement.span)),
                    };
                    if then_complete && else_complete {
                        merge_match_value_info(&mut info, combined);
                        return info;
                    }
                    merge_match_value_info(&mut info, combined);
                }
                _ => {}
            }
        }
        info.missing = true;
        info.missing_span = statements
            .last()
            .map(|statement| statement.span)
            .or(info.missing_span);
        info
    }

    fn match_statement_value_info(&mut self, statement: &Statement) -> MatchValueInfo {
        match &statement.kind {
            StatementKind::Return(_) => MatchValueInfo {
                exits: true,
                ..MatchValueInfo::default()
            },
            StatementKind::Block(block) => self.match_block_value_info(&block.statements),
            StatementKind::Expression(expression_statement) => {
                if let ExpressionKind::Yield(yield_expression) =
                    &expression_statement.expression.kind
                {
                    let value = yield_expression
                        .argument
                        .as_deref()
                        .and_then(|argument| self.static_type_for_expression(argument));
                    return MatchValueInfo {
                        unknown: value.is_none(),
                        values: value.into_iter().collect(),
                        ..MatchValueInfo::default()
                    };
                }
                if !expression_statement.has_semicolon {
                    let value = self.static_type_for_expression(&expression_statement.expression);
                    return MatchValueInfo {
                        unknown: value.is_none(),
                        values: value.into_iter().collect(),
                        ..MatchValueInfo::default()
                    };
                }
                MatchValueInfo {
                    missing: true,
                    missing_span: Some(statement.span),
                    ..MatchValueInfo::default()
                }
            }
            StatementKind::If(if_statement) => {
                let then_info = self.match_statement_value_info(&if_statement.then_branch);
                let Some(else_branch) = if_statement.else_branch.as_deref() else {
                    return MatchValueInfo {
                        values: then_info.values,
                        missing: !then_info.exits,
                        missing_span: Some(if_statement.span),
                        unknown: then_info.unknown,
                        ..MatchValueInfo::default()
                    };
                };
                let else_info = self.match_statement_value_info(else_branch);
                MatchValueInfo {
                    values: then_info
                        .values
                        .into_iter()
                        .chain(else_info.values)
                        .collect(),
                    exits: then_info.exits && else_info.exits,
                    missing: then_info.missing || else_info.missing,
                    unknown: then_info.unknown || else_info.unknown,
                    missing_span: then_info
                        .missing_span
                        .or(else_info.missing_span)
                        .or(Some(if_statement.span)),
                }
            }
            _ => MatchValueInfo {
                missing: true,
                missing_span: Some(statement.span),
                ..MatchValueInfo::default()
            },
        }
    }

    fn method_contracts(
        &self,
        class_name: &str,
        member: &str,
        is_static: bool,
        visited: &mut HashSet<String>,
    ) -> Option<Vec<CallableContract>> {
        if !visited.insert(class_name.to_owned()) {
            return Some(Vec::new());
        }
        let info = self.classes.get(class_name)?;
        let methods = if is_static {
            &info.static_methods
        } else {
            &info.instance_methods
        };
        if let Some(contracts) = methods.get(member) {
            return Some(contracts.clone());
        }
        let mut contracts = Vec::new();
        for base in &info.bases {
            let base_contracts = self.method_contracts(base, member, is_static, visited)?;
            contracts.extend(base_contracts);
        }
        Some(contracts)
    }

    fn promise_components_for_type(&self, type_id: usize) -> Option<(usize, usize)> {
        match self.types.get(type_id)? {
            StaticType::Promise { value, error } => Some((*value, *error)),
            _ => None,
        }
    }

    fn promise_receiver(&mut self, expression: &Expression) -> Option<(usize, usize)> {
        let type_id = self.static_type_for_expression(expression)?;
        self.promise_components_for_type(type_id)
    }

    fn is_promise_static_expression(&self, expression: &Expression) -> bool {
        if let Some(identifier) = direct_identifier(expression) {
            if self
                .lookup_type_binding(&identifier.name)
                .is_some_and(|binding| binding.canonical.as_deref() == Some("Promise"))
            {
                return true;
            }
        }
        let Some(path) = self.std_object_path(expression) else {
            return false;
        };
        let Some((namespace, member)) = path.rsplit_once('.') else {
            return false;
        };
        member == "Promise"
            && self.std_namespaces.get(namespace).is_some_and(|namespace| {
                namespace
                    .exports
                    .iter()
                    .any(|export| export.name == "Promise")
            })
    }

    fn promise_awaitable_components(&mut self, type_id: usize) -> (usize, usize) {
        match self.types.get(type_id).cloned() {
            Some(StaticType::Promise { value, error }) => (value, error),
            Some(StaticType::Union(members)) => {
                let mut values = Vec::new();
                let mut errors = Vec::new();
                for member in members {
                    let (value, error) = self.promise_awaitable_components(member);
                    values.push(value);
                    errors.push(error);
                }
                let value = self.intern_union(values);
                let error = self
                    .union_non_never_types(errors)
                    .unwrap_or_else(|| self.intern_type(StaticType::Never));
                (value, error)
            }
            _ => (type_id, self.intern_type(StaticType::Never)),
        }
    }

    fn promise_callback_is_absent(
        &mut self,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        index: usize,
    ) -> bool {
        if index < arguments.len() {
            let CallArgument::Expression(expression) = &arguments[index] else {
                return false;
            };
            let Some(type_id) = self.static_type_for_expression(expression) else {
                return false;
            };
            return matches!(
                self.types.get(type_id),
                Some(StaticType::Undefined | StaticType::Null)
            );
        }
        index == arguments.len() && trailing_closure.is_none()
    }

    fn promise_callback_static_type(
        &mut self,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        index: usize,
    ) -> Option<usize> {
        if index < arguments.len() {
            let CallArgument::Expression(expression) = &arguments[index] else {
                return None;
            };
            return self.static_type_for_expression(expression);
        }
        if index != arguments.len() {
            return None;
        }
        let closure = trailing_closure?;
        self.expression_static_types
            .get(&(closure.span.start, closure.span.end))
            .copied()
            .or_else(|| self.arrow_function_static_type(closure, None))
    }

    fn promise_callback_components(
        &mut self,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        index: usize,
    ) -> Option<(usize, usize)> {
        let type_id = self.promise_callback_static_type(arguments, trailing_closure, index)?;
        let StaticType::Function { signatures } = self.types.get(type_id).cloned()? else {
            return None;
        };
        if signatures.is_empty() {
            return None;
        }
        let mut values = Vec::new();
        let mut errors = Vec::new();
        for signature in signatures {
            let (value, error) = self.promise_awaitable_components(signature.return_type);
            values.push(value);
            errors.push(error);
        }
        let value = self.intern_union(values);
        let error = self
            .union_non_never_types(errors)
            .unwrap_or_else(|| self.intern_type(StaticType::Never));
        Some((value, error))
    }

    fn promise_method_return_type(
        &mut self,
        method: &str,
        value: usize,
        error: usize,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
    ) -> Option<usize> {
        let never = self.intern_type(StaticType::Never);
        let unknown = self.intern_type(StaticType::Unknown);
        let (value, error) = match method {
            "then" => {
                let fulfilled_absent =
                    self.promise_callback_is_absent(arguments, trailing_closure, 0);
                let rejected_absent =
                    self.promise_callback_is_absent(arguments, trailing_closure, 1);
                let mut values = Vec::new();
                let mut errors = Vec::new();
                if fulfilled_absent {
                    values.push(value);
                } else if let Some((callback_value, callback_error)) =
                    self.promise_callback_components(arguments, trailing_closure, 0)
                {
                    values.push(callback_value);
                    errors.push(callback_error);
                } else {
                    values.push(unknown);
                    errors.push(unknown);
                }
                if rejected_absent {
                    errors.push(error);
                } else if let Some((callback_value, callback_error)) =
                    self.promise_callback_components(arguments, trailing_closure, 1)
                {
                    values.push(callback_value);
                    errors.push(callback_error);
                } else {
                    values.push(unknown);
                    errors.push(unknown);
                }
                (
                    self.intern_union(values),
                    self.union_non_never_types(errors).unwrap_or(never),
                )
            }
            "catch" => {
                let mut values = Vec::new();
                let mut errors = Vec::new();
                if let Some((callback_value, callback_error)) =
                    self.promise_callback_components(arguments, trailing_closure, 0)
                {
                    values.push(callback_value);
                    errors.push(callback_error);
                } else {
                    values.push(unknown);
                    errors.push(error);
                }
                (
                    self.intern_union(values),
                    self.union_non_never_types(errors).unwrap_or(never),
                )
            }
            "finally" => {
                let mut errors = vec![error];
                if !self.promise_callback_is_absent(arguments, trailing_closure, 0) {
                    if let Some((_, callback_error)) =
                        self.promise_callback_components(arguments, trailing_closure, 0)
                    {
                        errors.push(callback_error);
                    } else {
                        errors.push(unknown);
                    }
                }
                (value, self.union_non_never_types(errors).unwrap_or(never))
            }
            _ => return None,
        };
        Some(self.intern_type(StaticType::Promise { value, error }))
    }

    fn promise_array_components(&mut self, type_id: usize) -> Option<(usize, usize)> {
        let (StaticType::Array(element) | StaticType::ReadonlyArray(element)) =
            self.types.get(type_id).cloned()?
        else {
            return None;
        };
        let mut values = Vec::new();
        let mut errors = Vec::new();
        self.collect_promise_array_element(element, &mut values, &mut errors);
        let value = self.intern_union(values);
        let error = self
            .union_non_never_types(errors)
            .unwrap_or_else(|| self.intern_type(StaticType::Never));
        Some((value, error))
    }

    fn collect_promise_array_element(
        &mut self,
        type_id: usize,
        values: &mut Vec<usize>,
        errors: &mut Vec<usize>,
    ) {
        match self.types.get(type_id).cloned() {
            Some(StaticType::Promise { value, error }) => {
                values.push(value);
                if !matches!(self.types.get(error), Some(StaticType::Never)) {
                    errors.push(error);
                }
            }
            Some(StaticType::Union(members)) => {
                for member in members {
                    self.collect_promise_array_element(member, values, errors);
                }
            }
            Some(StaticType::Never) => {}
            Some(_) => values.push(type_id),
            None => values.push(self.intern_type(StaticType::Unknown)),
        }
    }

    fn promise_static_call_type(
        &mut self,
        method: &str,
        arguments: &[CallArgument],
    ) -> Option<usize> {
        let argument = arguments.first().and_then(|argument| match argument {
            CallArgument::Expression(expression) => self.static_type_for_expression(expression),
            CallArgument::Spread(_) => None,
        });
        let never = self.intern_type(StaticType::Never);
        let void = self.intern_type(StaticType::Void);
        let unknown = self.intern_type(StaticType::Unknown);
        let result = match method {
            "resolve" => {
                let (value, error) = argument
                    .map(|argument| self.promise_awaitable_components(argument))
                    .unwrap_or((void, never));
                (value, error)
            }
            "reject" => (never, argument.unwrap_or(unknown)),
            "all" | "race" | "any" => {
                let (value, error) = argument
                    .and_then(|argument| self.promise_array_components(argument))
                    .unwrap_or((unknown, unknown));
                if method == "all" {
                    let array = self.intern_type(StaticType::Array(value));
                    (array, error)
                } else {
                    (value, error)
                }
            }
            "allSettled" => {
                let (value, error) = argument
                    .and_then(|argument| self.promise_array_components(argument))
                    .unwrap_or((unknown, unknown));
                let settled = self.intern_type(StaticType::GenericEnum {
                    name: "PromiseSettledResult".to_owned(),
                    arguments: vec![value, error],
                });
                let array = self.intern_type(StaticType::Array(settled));
                (array, never)
            }
            _ => return None,
        };
        Some(self.intern_type(StaticType::Promise {
            value: result.0,
            error: result.1,
        }))
    }

    fn call_expression_type(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
    ) -> Option<usize> {
        if let Some(identifier) = direct_identifier(callee) {
            if let Some(primitive) = self.conversion_result_type(&identifier.name) {
                return Some(self.intern_type(primitive));
            }
            if let Some(class_name) = self.value_class_name(&identifier.name) {
                return self
                    .constructor_call_type(
                        callee,
                        type_arguments,
                        arguments,
                        trailing_closure.is_some(),
                    )
                    .or_else(|| Some(self.intern_type(StaticType::Class(class_name))));
            }
            if let Some(contracts) = self.lookup_function_contracts(&identifier.name) {
                return self.generic_call_return(
                    &contracts,
                    type_arguments,
                    arguments,
                    trailing_closure.is_some(),
                    &HashMap::new(),
                );
            }
            if let Some(type_id) = self.static_type_for_expression(callee) {
                if matches!(
                    self.types.get(type_id),
                    Some(StaticType::Interface(_) | StaticType::GenericInterface { .. })
                ) {
                    if let Some(return_type) = self.interface_call_return_type(
                        type_id,
                        type_arguments,
                        arguments,
                        trailing_closure.is_some(),
                    ) {
                        return Some(return_type);
                    }
                }
            }
            if let Some(result) = self.constructor_value_call_type(
                callee,
                type_arguments,
                arguments,
                trailing_closure.is_some(),
            ) {
                return Some(result);
            }
            return self.static_function_call_return(
                callee,
                type_arguments,
                arguments,
                trailing_closure.is_some(),
            );
        }

        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return None;
        };
        if let Some(enum_name) = self.enum_key_for_expression(object) {
            if self
                .enums
                .get(&enum_name)
                .is_some_and(|info| info.members.contains(&property.name))
            {
                return self.enum_member_call_type(
                    &enum_name,
                    &property.name,
                    type_arguments,
                    arguments,
                );
            }
        }
        if self.namespace_member_expression_type(callee).is_some() {
            return self.static_function_call_return(
                callee,
                type_arguments,
                arguments,
                trailing_closure.is_some(),
            );
        }
        if self.is_promise_static_expression(object) {
            return self.promise_static_call_type(&property.name, arguments);
        }
        if let Some((value, error)) = self.promise_receiver(object) {
            return self.promise_method_return_type(
                &property.name,
                value,
                error,
                arguments,
                trailing_closure,
            );
        }

        let receiver = self.known_receiver(object)?;
        let class_parameter_count = self
            .classes
            .get(&receiver.class_name)
            .map(|info| info.type_parameters.len())
            .unwrap_or(0);
        if class_parameter_count != 0 && receiver.class_arguments.len() != class_parameter_count {
            return None;
        }
        let contracts = self.method_contracts(
            &receiver.class_name,
            &property.name,
            receiver.is_static,
            &mut HashSet::new(),
        )?;
        let base_substitutions =
            self.class_type_substitutions(&receiver.class_name, &receiver.class_arguments);
        self.generic_call_return(
            &contracts,
            type_arguments,
            arguments,
            trailing_closure.is_some(),
            &base_substitutions,
        )
    }

    fn static_literal_type_for_expression(&mut self, expression: &Expression) -> Option<usize> {
        match &expression.kind {
            ExpressionKind::Parenthesized(inner) => {
                return self.static_literal_type_for_expression(inner);
            }
            ExpressionKind::NumberLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::Number(
                    normalized_number_literal(value),
                ))));
            }
            ExpressionKind::StringLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::String(
                    value.value.clone(),
                ))));
            }
            ExpressionKind::BigIntLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::BigInt(
                    normalized_bigint_literal(value),
                ))));
            }
            ExpressionKind::BooleanLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::Boolean(*value))));
            }
            ExpressionKind::NullLiteral => return Some(self.intern_type(StaticType::Null)),
            ExpressionKind::UndefinedLiteral => {
                return Some(self.intern_type(StaticType::Undefined));
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Positive,
                operand,
            } => return self.static_literal_type_for_expression(operand),
            ExpressionKind::Unary {
                operator: UnaryOperator::Negate,
                operand,
            } => {
                return match &operand.kind {
                    ExpressionKind::NumberLiteral(value) => {
                        Some(self.intern_type(StaticType::Literal(StaticLiteral::Number(
                            normalized_number_literal(&format!("-{value}")),
                        ))))
                    }
                    ExpressionKind::BigIntLiteral(value) => {
                        Some(self.intern_type(StaticType::Literal(StaticLiteral::BigInt(
                            normalized_bigint_literal(&format!("-{value}")),
                        ))))
                    }
                    ExpressionKind::Parenthesized(inner) => self
                        .static_literal_type_for_expression(inner)
                        .and_then(|type_id| match self.types.get(type_id).cloned() {
                            Some(StaticType::Literal(StaticLiteral::Number(value))) => {
                                Some(self.intern_type(StaticType::Literal(StaticLiteral::Number(
                                    normalized_number_literal(&format!("-{value}")),
                                ))))
                            }
                            Some(StaticType::Literal(StaticLiteral::BigInt(value))) => {
                                Some(self.intern_type(StaticType::Literal(StaticLiteral::BigInt(
                                    normalized_bigint_literal(&format!("-{value}")),
                                ))))
                            }
                            _ => None,
                        }),
                    _ => None,
                };
            }
            _ => {}
        }
        None
    }

    fn static_type_for_expression(&mut self, expression: &Expression) -> Option<usize> {
        if let Some(type_id) = self
            .expression_static_types
            .get(&(expression.span.start, expression.span.end))
            .copied()
        {
            return Some(type_id);
        }
        match &expression.kind {
            ExpressionKind::Parenthesized(inner) => return self.static_type_for_expression(inner),
            ExpressionKind::Identifier(identifier) => {
                let binding = self.lookup(&identifier.name)?;
                if let Some(type_id) = binding
                    .type_id
                    .filter(|_| self.binding_static_type(binding).is_some())
                {
                    return Some(type_id);
                }
                if binding.kind == BindingKind::Function {
                    return self.function_value_static_type(&identifier.name);
                }
                if binding.kind == BindingKind::Class {
                    return Some(self.constructor_static_type(&identifier.name));
                }
                return None;
            }
            ExpressionKind::NumberLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::Number(
                    normalized_number_literal(value),
                ))));
            }
            ExpressionKind::StringLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::String(
                    value.value.clone(),
                ))));
            }
            ExpressionKind::Template(_) => {
                return Some(self.intern_type(StaticType::String));
            }
            ExpressionKind::BigIntLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::BigInt(
                    normalized_bigint_literal(value),
                ))));
            }
            ExpressionKind::BooleanLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::Boolean(*value))));
            }
            ExpressionKind::ArrayLiteral(elements) => {
                let mut element_types = Vec::new();
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            let element_type = self.static_type_for_expression(expression)?;
                            element_types.push(self.widen_literal_type(element_type));
                        }
                        ArrayElement::Spread(spread) => match self.spread_expansion(spread) {
                            SpreadExpansion::Exact(elements) => {
                                element_types.extend(
                                    elements
                                        .into_iter()
                                        .map(|element| self.widen_literal_type(element)),
                                );
                            }
                            SpreadExpansion::Sequence(element) => {
                                element_types.push(self.widen_literal_type(element));
                            }
                            SpreadExpansion::Unknown | SpreadExpansion::Invalid(_) => {
                                return Some(self.intern_type(StaticType::Unknown));
                            }
                        },
                        ArrayElement::Hole => return None,
                    }
                }
                let element = if element_types.is_empty() {
                    self.intern_type(StaticType::Never)
                } else {
                    self.intern_union(element_types)
                };
                return Some(self.intern_type(StaticType::Array(element)));
            }
            ExpressionKind::NullLiteral => return Some(self.intern_type(StaticType::Null)),
            ExpressionKind::UndefinedLiteral => {
                return Some(self.intern_type(StaticType::Undefined));
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                ..
            } => {
                return self.call_expression_type(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                );
            }
            ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                return self.constructor_call_type(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.is_some(),
                );
            }
            ExpressionKind::Member {
                object,
                property,
                optional: _,
            } => {
                if let Some(type_id) = self.namespace_member_expression_type(expression) {
                    return Some(type_id);
                }
                if let Some(receiver) = self.known_receiver(object) {
                    match self.class_member_contract_in_position(
                        &receiver.class_name,
                        &property.name,
                        receiver.is_static,
                        &mut HashSet::new(),
                    ) {
                        Some(ClassMemberContract::Property(property_contract)) => {
                            let substitutions = self.class_type_substitutions(
                                &receiver.class_name,
                                &receiver.class_arguments,
                            );
                            if let Some(type_id) = property_contract
                                .type_node
                                .as_ref()
                                .and_then(|type_node| {
                                    self.static_type_for_annotation_inner(
                                        type_node,
                                        &substitutions,
                                        &mut HashSet::new(),
                                    )
                                })
                                .or_else(|| {
                                    property_contract
                                        .initializer
                                        .as_ref()
                                        .and_then(|initializer| {
                                            self.static_type_for_expression(initializer)
                                        })
                                })
                            {
                                return Some(type_id);
                            }
                        }
                        Some(ClassMemberContract::Method(methods)) if !methods.is_empty() => {
                            let signatures = methods
                                .iter()
                                .map(|contract| {
                                    self.static_function_signature_for_contract(contract)
                                })
                                .collect::<Vec<_>>();
                            return Some(self.intern_type(StaticType::Function { signatures }));
                        }
                        _ => {}
                    }
                }
                let identifier = direct_identifier(object)?;
                let binding = self.lookup(&identifier.name)?;
                if binding.kind == BindingKind::Enum {
                    return Some(self.intern_type(StaticType::Enum(identifier.name.clone())));
                }
            }
            ExpressionKind::Index { object, index, .. } => {
                let object_type = self.static_type_for_expression(object)?;
                return match self.index_read_resolution(object_type, index) {
                    OperatorTypeResolution::Known(type_id) => Some(type_id),
                    OperatorTypeResolution::Unsupported | OperatorTypeResolution::Unknown => None,
                };
            }
            ExpressionKind::Await(inner) => {
                let inner = self.static_type_for_expression(inner)?;
                return self.awaited_type(inner);
            }
            ExpressionKind::Conditional {
                when_true,
                when_false,
                ..
            } => {
                let when_true = self.static_type_for_expression(when_true)?;
                let when_false = self.static_type_for_expression(when_false)?;
                if let Some(common) = self.common_type_for_values(&[when_true, when_false]) {
                    return Some(common);
                }
                let key = (
                    expression.span.start,
                    expression.span.end,
                    "conditional-type",
                );
                if self.reported_expression_errors.insert(key) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        expression.span,
                        "conditional-type",
                        format!(
                            "conditional branches have no unique common type (`{}` and `{}`); add an explicit type annotation",
                            self.display_static_type(when_true),
                            self.display_static_type(when_false)
                        ),
                    ));
                }
                return None;
            }
            ExpressionKind::Match(match_expression) => {
                return self.match_expression_type(match_expression, true);
            }
            ExpressionKind::As { type_node, .. } => {
                return self.static_type_for_annotation(type_node);
            }
            ExpressionKind::InstanceOf { .. } => {
                return Some(self.intern_type(StaticType::Boolean));
            }
            ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                if *operator == AssignmentOperator::Assign {
                    return self.static_type_for_expression(value);
                }
                let binary = compound_assignment_binary_operator(*operator)?;
                return match self.binary_operator_resolution(target, value, binary) {
                    OperatorTypeResolution::Known(type_id) => Some(type_id),
                    OperatorTypeResolution::Unsupported | OperatorTypeResolution::Unknown => None,
                };
            }
            ExpressionKind::Unary { operator, operand } => {
                return self.unary_expression_type(operand, *operator);
            }
            ExpressionKind::Update {
                operator,
                prefix,
                operand,
            } => {
                return match self.update_operation_resolution(operand, *operator) {
                    OperatorTypeResolution::Known(type_id) if *prefix => Some(type_id),
                    OperatorTypeResolution::Known(_) => self.static_type_for_expression(operand),
                    OperatorTypeResolution::Unsupported | OperatorTypeResolution::Unknown => None,
                };
            }
            ExpressionKind::Binary {
                left,
                right,
                operator,
            } => return self.binary_expression_type(left, right, *operator),
            ExpressionKind::Arrow(arrow) => return self.arrow_function_static_type(arrow, None),
            ExpressionKind::Function(function) => {
                return self.callable_static_type(
                    &function.type_parameters,
                    &function.parameters,
                    function.return_type.as_ref(),
                    function.is_async,
                );
            }
            _ => {}
        }
        None
    }

    fn unary_expression_type(
        &mut self,
        operand: &Expression,
        operator: UnaryOperator,
    ) -> Option<usize> {
        match self.unary_operator_resolution(operand, operator) {
            OperatorTypeResolution::Known(type_id) => Some(type_id),
            OperatorTypeResolution::Unsupported | OperatorTypeResolution::Unknown => None,
        }
    }

    fn binary_expression_type(
        &mut self,
        left: &Expression,
        right: &Expression,
        operator: BinaryOperator,
    ) -> Option<usize> {
        match self.binary_operator_resolution(left, right, operator) {
            OperatorTypeResolution::Known(type_id) => Some(type_id),
            OperatorTypeResolution::Unsupported | OperatorTypeResolution::Unknown => None,
        }
    }

    fn unary_operator_resolution(
        &mut self,
        operand: &Expression,
        operator: UnaryOperator,
    ) -> OperatorTypeResolution {
        let operand_type = self.static_type_for_expression(operand);
        let Some(operand_type) = operand_type else {
            return OperatorTypeResolution::Unknown;
        };
        if let Some(type_id) = self.primitive_unary_result(operand_type, operator) {
            return OperatorTypeResolution::Known(type_id);
        }
        let (protocol, method) = unary_operator_protocol(operator);
        self.protocol_operator_result(operand_type, None, protocol, method, false)
    }

    fn primitive_unary_result(&mut self, operand: usize, operator: UnaryOperator) -> Option<usize> {
        let operand = self.widened_primitive_type(operand)?;
        match (operator, operand) {
            (UnaryOperator::Not, StaticType::Boolean) => {
                Some(self.intern_type(StaticType::Boolean))
            }
            (
                UnaryOperator::Positive | UnaryOperator::Negate | UnaryOperator::BitwiseNot,
                StaticType::Number,
            ) => Some(self.intern_type(StaticType::Number)),
            (
                UnaryOperator::Positive | UnaryOperator::Negate | UnaryOperator::BitwiseNot,
                StaticType::BigInt,
            ) => Some(self.intern_type(StaticType::BigInt)),
            _ => None,
        }
    }

    fn widened_primitive_type(&self, type_id: usize) -> Option<StaticType> {
        match self.types.get(type_id)? {
            StaticType::Literal(literal) => Some(literal.primitive()),
            static_type => Some(static_type.clone()),
        }
    }

    fn widen_literal_type(&mut self, type_id: usize) -> usize {
        match self.types.get(type_id).cloned() {
            Some(StaticType::Literal(literal)) => self.intern_type(literal.primitive()),
            Some(StaticType::Union(members)) => {
                let members = members
                    .into_iter()
                    .map(|member| self.widen_literal_type(member))
                    .collect::<Vec<_>>();
                self.intern_union(members)
            }
            _ => type_id,
        }
    }

    fn binary_operator_resolution(
        &mut self,
        left: &Expression,
        right: &Expression,
        operator: BinaryOperator,
    ) -> OperatorTypeResolution {
        if operator == BinaryOperator::NullishCoalescing {
            let left_type = self.static_type_for_expression(left);
            let right_type = self.static_type_for_expression(right);
            return match (left_type, right_type) {
                (Some(left_type), Some(right_type)) => {
                    let Some(left_type) = self.non_nullish_type(left_type) else {
                        return OperatorTypeResolution::Unknown;
                    };
                    OperatorTypeResolution::Known(self.intern_union([left_type, right_type]))
                }
                (None, Some(right_type)) => OperatorTypeResolution::Known(right_type),
                (Some(left_type), None) => OperatorTypeResolution::Known(left_type),
                (None, None) => OperatorTypeResolution::Unknown,
            };
        }

        let left_type = self.static_type_for_expression(left);
        let right_type = self.static_type_for_expression(right);
        let (Some(left_type), Some(right_type)) = (left_type, right_type) else {
            return OperatorTypeResolution::Unknown;
        };

        if matches!(
            operator,
            BinaryOperator::Equal
                | BinaryOperator::StrictEqual
                | BinaryOperator::NotEqual
                | BinaryOperator::StrictNotEqual
        ) {
            if self.protocol_method_available(left_type, "Equatable", "equals") {
                return self.protocol_operator_result(
                    left_type,
                    Some(right),
                    "Equatable",
                    "equals",
                    true,
                );
            }
            return OperatorTypeResolution::Known(self.intern_type(StaticType::Boolean));
        }

        if let Some(type_id) = self.primitive_binary_result(left_type, right_type, operator) {
            return OperatorTypeResolution::Known(type_id);
        }

        let Some((protocol, method)) = binary_operator_protocol(operator) else {
            return OperatorTypeResolution::Unsupported;
        };
        let boolean_result = matches!(
            operator,
            BinaryOperator::Equal
                | BinaryOperator::StrictEqual
                | BinaryOperator::NotEqual
                | BinaryOperator::StrictNotEqual
                | BinaryOperator::Less
                | BinaryOperator::LessEqual
                | BinaryOperator::Greater
                | BinaryOperator::GreaterEqual
                | BinaryOperator::LogicalAnd
                | BinaryOperator::LogicalOr
        );
        let protocol_available = self.protocol_method_available(left_type, protocol, method);
        let result =
            self.protocol_operator_result(left_type, Some(right), protocol, method, boolean_result);
        if matches!(
            operator,
            BinaryOperator::Equal
                | BinaryOperator::StrictEqual
                | BinaryOperator::NotEqual
                | BinaryOperator::StrictNotEqual
        ) && result == OperatorTypeResolution::Unsupported
            && !protocol_available
        {
            return OperatorTypeResolution::Known(self.intern_type(StaticType::Boolean));
        }
        result
    }

    fn primitive_binary_result(
        &mut self,
        left: usize,
        right: usize,
        operator: BinaryOperator,
    ) -> Option<usize> {
        let left = self.widened_primitive_type(left)?;
        let right = self.widened_primitive_type(right)?;
        let same = |primitive: StaticType| {
            std::mem::discriminant(&left) == std::mem::discriminant(&primitive)
                && std::mem::discriminant(&right) == std::mem::discriminant(&primitive)
        };
        match operator {
            BinaryOperator::Equal
            | BinaryOperator::StrictEqual
            | BinaryOperator::NotEqual
            | BinaryOperator::StrictNotEqual => None,
            BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr => {
                if matches!(&left, StaticType::Boolean) && matches!(&right, StaticType::Boolean) {
                    Some(self.intern_type(StaticType::Boolean))
                } else {
                    None
                }
            }
            BinaryOperator::Less
            | BinaryOperator::LessEqual
            | BinaryOperator::Greater
            | BinaryOperator::GreaterEqual => {
                if same(StaticType::Number) || same(StaticType::String) || same(StaticType::BigInt)
                {
                    Some(self.intern_type(StaticType::Boolean))
                } else {
                    None
                }
            }
            BinaryOperator::Add => {
                if same(StaticType::Number) {
                    Some(self.intern_type(StaticType::Number))
                } else if same(StaticType::String) {
                    Some(self.intern_type(StaticType::String))
                } else if same(StaticType::BigInt) {
                    Some(self.intern_type(StaticType::BigInt))
                } else {
                    None
                }
            }
            BinaryOperator::Subtract
            | BinaryOperator::Multiply
            | BinaryOperator::Divide
            | BinaryOperator::Remainder
            | BinaryOperator::Exponent => {
                if same(StaticType::Number) {
                    Some(self.intern_type(StaticType::Number))
                } else if same(StaticType::BigInt) {
                    Some(self.intern_type(StaticType::BigInt))
                } else {
                    None
                }
            }
            BinaryOperator::BitwiseAnd
            | BinaryOperator::BitwiseOr
            | BinaryOperator::BitwiseXor
            | BinaryOperator::ShiftLeft
            | BinaryOperator::ShiftRight
            | BinaryOperator::UnsignedShiftRight => {
                if same(StaticType::Number) {
                    Some(self.intern_type(StaticType::Number))
                } else if same(StaticType::BigInt) {
                    Some(self.intern_type(StaticType::BigInt))
                } else {
                    None
                }
            }
            BinaryOperator::NullishCoalescing => None,
        }
    }

    fn protocol_operator_result(
        &mut self,
        receiver: usize,
        operand: Option<&Expression>,
        protocol: &str,
        method: &str,
        boolean_result: bool,
    ) -> OperatorTypeResolution {
        if self
            .std_protocol_signature(receiver, protocol, method)
            .is_some()
        {
            return self.static_protocol_operator_result(
                receiver,
                operand,
                protocol,
                method,
                boolean_result,
            );
        }
        let Some(contracts) = self.protocol_method_contracts(receiver, protocol, method) else {
            return OperatorTypeResolution::Unsupported;
        };
        let arguments = operand
            .map(|operand| vec![CallArgument::Expression(operand.clone())])
            .unwrap_or_default();
        let substitutions = self.protocol_receiver_substitutions(receiver);
        let Some(return_type) =
            self.generic_call_return(&contracts, &[], &arguments, false, &substitutions)
        else {
            return OperatorTypeResolution::Unsupported;
        };
        if boolean_result {
            OperatorTypeResolution::Known(self.intern_type(StaticType::Boolean))
        } else {
            OperatorTypeResolution::Known(return_type)
        }
    }

    fn protocol_method_contracts(
        &self,
        receiver: usize,
        protocol: &str,
        method: &str,
    ) -> Option<Vec<CallableContract>> {
        let (receiver_name, is_interface) = match self.types.get(receiver)? {
            StaticType::Class(name) | StaticType::GenericClass { name, .. } => {
                (name.as_str(), false)
            }
            StaticType::Interface(name) | StaticType::GenericInterface { name, .. } => {
                (name.as_str(), true)
            }
            _ => return None,
        };
        if is_interface {
            if !self.interface_implements_std_protocol(receiver_name, protocol) {
                return None;
            }
        } else if !self.class_implements_std_interface(receiver_name, protocol) {
            return None;
        }

        if !is_interface {
            let contracts =
                self.method_contracts(receiver_name, method, false, &mut HashSet::new())?;
            if !contracts.is_empty() {
                return Some(contracts);
            }
            return None;
        }

        self.classes
            .get(receiver_name)
            .and_then(|info| info.instance_methods.get(method))
            .filter(|contracts| !contracts.is_empty())
            .cloned()
    }

    fn protocol_method_available(&mut self, receiver: usize, protocol: &str, method: &str) -> bool {
        self.std_protocol_signature(receiver, protocol, method)
            .is_some()
            || self
                .protocol_method_contracts(receiver, protocol, method)
                .is_some()
    }

    fn std_protocol_type_arguments_for_receiver(
        &mut self,
        receiver: usize,
        protocol: &str,
    ) -> Option<Vec<usize>> {
        match self.types.get(receiver).cloned()? {
            StaticType::Interface(name) => self.std_protocol_type_arguments_for_named(
                &name,
                &[],
                protocol,
                &mut HashSet::new(),
            ),
            StaticType::GenericInterface { name, arguments } => self
                .std_protocol_type_arguments_for_named(
                    &name,
                    &arguments,
                    protocol,
                    &mut HashSet::new(),
                ),
            StaticType::Class(name) => self.std_protocol_type_arguments_for_named(
                &name,
                &[],
                protocol,
                &mut HashSet::new(),
            ),
            StaticType::GenericClass { name, arguments } => self
                .std_protocol_type_arguments_for_named(
                    &name,
                    &arguments,
                    protocol,
                    &mut HashSet::new(),
                ),
            _ => None,
        }
    }

    fn std_protocol_type_arguments_for_named(
        &mut self,
        name: &str,
        arguments: &[usize],
        protocol: &str,
        visited: &mut HashSet<String>,
    ) -> Option<Vec<usize>> {
        if self.std_interface_identity(name) == Some(protocol) {
            return Some(arguments.to_vec());
        }
        if self.interfaces.contains_key(name) {
            return self.interface_std_protocol_type_arguments(name, arguments, protocol, visited);
        }
        if self.classes.contains_key(name) {
            return self.class_std_protocol_type_arguments(name, arguments, protocol, visited);
        }
        None
    }

    fn interface_std_protocol_type_arguments(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        protocol: &str,
        visited: &mut HashSet<String>,
    ) -> Option<Vec<usize>> {
        let visit_key = format!("interface:{interface_name}<{arguments:?}>:{protocol}");
        if !visited.insert(visit_key) {
            return None;
        }
        let contract = self.interfaces.get(interface_name)?.clone();
        let substitutions = self.type_parameter_substitutions(&contract.type_parameters, arguments);
        for base in &contract.base_types {
            if let Some(base_id) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            {
                if let Some((base_name, base_arguments)) = self.interface_type_parts(base_id) {
                    if let Some(arguments) = self.std_protocol_type_arguments_for_named(
                        &base_name,
                        &base_arguments,
                        protocol,
                        visited,
                    ) {
                        return Some(arguments);
                    }
                }
            }
        }
        None
    }

    fn class_std_protocol_type_arguments(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        protocol: &str,
        visited: &mut HashSet<String>,
    ) -> Option<Vec<usize>> {
        let visit_key = format!("class:{class_name}<{arguments:?}>:{protocol}");
        if !visited.insert(visit_key) {
            return None;
        }
        let info = self.classes.get(class_name)?.clone();
        let substitutions = self.class_type_substitutions(class_name, arguments);
        for implemented in &info.implemented_interface_types {
            if let Some(implemented_id) = self.static_type_for_annotation_inner(
                implemented,
                &substitutions,
                &mut HashSet::new(),
            ) {
                if let Some((implemented_name, implemented_arguments)) =
                    self.interface_type_parts(implemented_id)
                {
                    if let Some(arguments) = self.std_protocol_type_arguments_for_named(
                        &implemented_name,
                        &implemented_arguments,
                        protocol,
                        visited,
                    ) {
                        return Some(arguments);
                    }
                }
            }
        }
        for base in &info.base_types {
            let Some(base_id) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            match self.types.get(base_id).cloned() {
                Some(StaticType::Class(base_name)) => {
                    if let Some(arguments) =
                        self.class_std_protocol_type_arguments(&base_name, &[], protocol, visited)
                    {
                        return Some(arguments);
                    }
                }
                Some(StaticType::GenericClass {
                    name,
                    arguments: base_arguments,
                }) => {
                    if let Some(arguments) = self.class_std_protocol_type_arguments(
                        &name,
                        &base_arguments,
                        protocol,
                        visited,
                    ) {
                        return Some(arguments);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn std_protocol_signature_from_arguments(
        &mut self,
        protocol: &str,
        method: &str,
        arguments: &[usize],
        receiver: usize,
    ) -> Option<StaticProtocolSignature> {
        let expected_method = match protocol {
            "Addition" => "add",
            "Subtraction" => "subtract",
            "Multiplication" => "multiply",
            "Division" => "divide",
            "Remainder" => "remainder",
            "Exponentiation" => "exponentiate",
            "BitwiseAnd" => "bitwiseAnd",
            "BitwiseOr" => "bitwiseOr",
            "BitwiseXor" => "bitwiseXor",
            "LeftShift" => "leftShift",
            "RightShift" => "rightShift",
            "UnsignedRightShift" => "unsignedRightShift",
            "Positive" => "positive",
            "Negation" => "negate",
            "LogicalNot" => "not",
            "BitwiseNot" => "bitwiseNot",
            "Equatable" => "equals",
            "Comparable" => "compareTo",
            "IndexReadable" => "get",
            "IndexWritable" => "set",
            _ => return None,
        };
        if method != expected_method {
            return None;
        }

        let operand = |index: usize, default: Option<usize>| {
            arguments.get(index).copied().or(default).or(Some(receiver))
        };
        let boolean = self.intern_type(StaticType::Boolean);
        let void = self.intern_type(StaticType::Void);
        let ordering = self.intern_type(StaticType::Enum("Ordering".to_owned()));
        let number = self.intern_type(StaticType::Number);
        match protocol {
            "Addition" | "Subtraction" | "Multiplication" | "Division" | "Remainder"
            | "Exponentiation" | "BitwiseAnd" | "BitwiseOr" | "BitwiseXor" => {
                Some(StaticProtocolSignature {
                    parameters: vec![operand(0, Some(receiver))?],
                    return_type: operand(1, Some(receiver))?,
                })
            }
            "LeftShift" | "RightShift" | "UnsignedRightShift" => Some(StaticProtocolSignature {
                parameters: vec![operand(0, Some(number))?],
                return_type: operand(1, Some(receiver))?,
            }),
            "Positive" | "Negation" | "BitwiseNot" => Some(StaticProtocolSignature {
                parameters: Vec::new(),
                return_type: operand(0, Some(receiver))?,
            }),
            "LogicalNot" => Some(StaticProtocolSignature {
                parameters: Vec::new(),
                return_type: boolean,
            }),
            "Equatable" => Some(StaticProtocolSignature {
                parameters: vec![operand(0, Some(receiver))?],
                return_type: boolean,
            }),
            "Comparable" => Some(StaticProtocolSignature {
                parameters: vec![operand(0, Some(receiver))?],
                return_type: ordering,
            }),
            "IndexReadable" => Some(StaticProtocolSignature {
                parameters: vec![arguments.first().copied()?],
                return_type: arguments.get(1).copied()?,
            }),
            "IndexWritable" => Some(StaticProtocolSignature {
                parameters: vec![arguments.first().copied()?, arguments.get(1).copied()?],
                return_type: void,
            }),
            _ => None,
        }
    }

    fn std_protocol_signature(
        &mut self,
        receiver: usize,
        protocol: &str,
        method: &str,
    ) -> Option<StaticProtocolSignature> {
        let arguments = self.std_protocol_type_arguments_for_receiver(receiver, protocol)?;
        self.std_protocol_signature_from_arguments(protocol, method, &arguments, receiver)
    }

    fn static_protocol_operator_result(
        &mut self,
        receiver: usize,
        operand: Option<&Expression>,
        protocol: &str,
        method: &str,
        boolean_result: bool,
    ) -> OperatorTypeResolution {
        let Some(signature) = self.std_protocol_signature(receiver, protocol, method) else {
            return OperatorTypeResolution::Unsupported;
        };
        if let Some(operand) = operand {
            let Some(actual) = self.static_type_for_expression(operand) else {
                return OperatorTypeResolution::Unknown;
            };
            let Some(expected) = signature.parameters.first().copied() else {
                return OperatorTypeResolution::Unsupported;
            };
            if !self.static_types_compatible(expected, actual) {
                return OperatorTypeResolution::Unsupported;
            }
        }
        if boolean_result {
            OperatorTypeResolution::Known(self.intern_type(StaticType::Boolean))
        } else {
            OperatorTypeResolution::Known(signature.return_type)
        }
    }

    fn protocol_receiver_substitutions(&self, receiver: usize) -> HashMap<String, usize> {
        match self.types.get(receiver) {
            Some(StaticType::GenericClass { name, arguments }) => {
                self.class_type_substitutions(name, arguments)
            }
            Some(StaticType::GenericInterface { name, arguments }) => self
                .interfaces
                .get(name)
                .map(|contract| {
                    contract
                        .type_parameters
                        .iter()
                        .zip(arguments)
                        .map(|(parameter, argument)| (parameter.name.name.clone(), *argument))
                        .collect()
                })
                .unwrap_or_default(),
            _ => HashMap::new(),
        }
    }

    fn check_unary_operator(&mut self, operand: &Expression, operator: UnaryOperator, span: Span) {
        if operator == UnaryOperator::Not && self.std_value_name(operand) == Some("LogicalNot") {
            if self.reported_operator_errors.insert((span.start, span.end)) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "operator-protocol",
                    "`LogicalNot.not()` is a static protocol operation and cannot be used as a unary `!` operator",
                ));
            }
            return;
        }
        if self.unary_operator_resolution(operand, operator) != OperatorTypeResolution::Unsupported
        {
            return;
        }
        let (protocol, method) = unary_operator_protocol(operator);
        self.report_operator_protocol(span, protocol, method);
    }

    fn check_binary_operator(
        &mut self,
        left: &Expression,
        right: &Expression,
        operator: BinaryOperator,
        span: Span,
    ) {
        if self.binary_operator_resolution(left, right, operator)
            != OperatorTypeResolution::Unsupported
        {
            return;
        }
        let Some((protocol, method)) = binary_operator_protocol(operator) else {
            if self.reported_operator_errors.insert((span.start, span.end)) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "logical-operand-type",
                    "logical operators require both operands to have type `Boolean`",
                ));
            }
            return;
        };
        self.report_operator_protocol(span, protocol, method);
    }

    fn report_operator_protocol(&mut self, span: Span, protocol: &str, method: &str) {
        if !self.reported_operator_errors.insert((span.start, span.end)) {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "operator-protocol",
            format!(
                "operator requires the receiver to implement `{protocol}.{method}` with a compatible operand"
            ),
        ));
    }

    fn index_read_resolution(
        &mut self,
        object_type: usize,
        index: &Expression,
    ) -> OperatorTypeResolution {
        let object_type = self.types.get(object_type).cloned();
        let Some(object_type) = object_type else {
            return OperatorTypeResolution::Unknown;
        };
        match object_type {
            StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements) => {
                self.tuple_index_type(&elements, index).map_or(
                    OperatorTypeResolution::Unknown,
                    OperatorTypeResolution::Known,
                )
            }
            StaticType::Array(element) | StaticType::ReadonlyArray(element) => {
                OperatorTypeResolution::Known(element)
            }
            StaticType::String | StaticType::Literal(StaticLiteral::String(_)) => {
                OperatorTypeResolution::Known(self.intern_type(StaticType::String))
            }
            StaticType::Unknown | StaticType::Never => OperatorTypeResolution::Unknown,
            _ => {
                let object_type = self.intern_type(object_type);
                self.protocol_operator_result(
                    object_type,
                    Some(index),
                    "IndexReadable",
                    "get",
                    false,
                )
            }
        }
    }

    fn check_index_read(&mut self, object: &Expression, index: &Expression, span: Span) {
        let Some(object_type) = self.static_type_for_expression(object) else {
            return;
        };
        match self.index_read_resolution(object_type, index) {
            OperatorTypeResolution::Unsupported => {
                self.report_operator_protocol(span, "IndexReadable", "get");
            }
            OperatorTypeResolution::Known(_) | OperatorTypeResolution::Unknown => {}
        }
    }

    fn index_storage_type(&mut self, object_type: usize, index: &Expression) -> Option<usize> {
        match self.types.get(object_type).cloned()? {
            StaticType::Tuple(elements) => self.tuple_index_type(&elements, index),
            StaticType::ReadonlyTuple(_) => None,
            StaticType::Array(element) | StaticType::ReadonlyArray(element) => Some(element),
            StaticType::Unknown | StaticType::Never | StaticType::String => None,
            _ => self.protocol_method_parameter_type(object_type, "IndexWritable", "set", 1),
        }
    }

    fn protocol_method_parameter_type(
        &mut self,
        receiver: usize,
        protocol: &str,
        method: &str,
        parameter_index: usize,
    ) -> Option<usize> {
        if let Some(signature) = self.std_protocol_signature(receiver, protocol, method) {
            return signature.parameters.get(parameter_index).copied();
        }
        let contracts = self.protocol_method_contracts(receiver, protocol, method)?;
        let substitutions = self.protocol_receiver_substitutions(receiver);
        let mut candidates = Vec::new();
        for contract in contracts {
            let Some(type_node) = contract
                .parameters
                .get(parameter_index)
                .and_then(|parameter| parameter.type_node.as_ref())
            else {
                continue;
            };
            if let Some(type_id) = self.static_type_for_annotation_inner(
                type_node,
                &substitutions,
                &mut HashSet::new(),
            ) {
                if !candidates.contains(&type_id) {
                    candidates.push(type_id);
                }
            }
        }
        (candidates.len() == 1).then(|| candidates[0])
    }

    fn protocol_method_returns_void(
        &mut self,
        receiver: usize,
        protocol: &str,
        method: &str,
    ) -> bool {
        if let Some(signature) = self.std_protocol_signature(receiver, protocol, method) {
            return self.is_void_type(signature.return_type);
        }
        let Some(contracts) = self.protocol_method_contracts(receiver, protocol, method) else {
            return false;
        };
        let substitutions = self.protocol_receiver_substitutions(receiver);
        contracts.iter().all(|contract| {
            contract
                .return_type
                .as_ref()
                .and_then(|type_node| {
                    self.static_type_for_annotation_inner(
                        type_node,
                        &substitutions,
                        &mut HashSet::new(),
                    )
                })
                .is_some_and(|type_id| matches!(self.types.get(type_id), Some(StaticType::Void)))
        })
    }

    fn assignment_target_type(&mut self, target: &Expression) -> Option<usize> {
        match &target.kind {
            ExpressionKind::Identifier(identifier) => self
                .lookup(&identifier.name)
                .and_then(|binding| binding.type_id),
            ExpressionKind::Member {
                object, property, ..
            } => {
                if let Some(namespace) = self.namespace_path_key(object) {
                    if let Some(type_id) =
                        self.namespace_member_static_type(&namespace, &property.name)
                    {
                        return Some(type_id);
                    }
                }
                let receiver = self.known_receiver(object)?;
                let ClassMemberContract::Property(property_contract) = self
                    .class_member_contract_in_position(
                        &receiver.class_name,
                        &property.name,
                        receiver.is_static,
                        &mut HashSet::new(),
                    )?
                else {
                    return None;
                };
                let substitutions =
                    self.class_type_substitutions(&receiver.class_name, &receiver.class_arguments);
                property_contract
                    .type_node
                    .as_ref()
                    .and_then(|type_node| {
                        self.static_type_for_annotation_inner(
                            type_node,
                            &substitutions,
                            &mut HashSet::new(),
                        )
                    })
                    .or_else(|| {
                        property_contract
                            .initializer
                            .as_ref()
                            .and_then(|initializer| self.static_type_for_expression(initializer))
                    })
            }
            ExpressionKind::Index { object, index, .. } => {
                let object_type = self.static_type_for_expression(object)?;
                self.index_storage_type(object_type, index)
            }
            ExpressionKind::Parenthesized(inner) => self.assignment_target_type(inner),
            _ => None,
        }
    }

    fn check_index_write(&mut self, target: &Expression, value: Option<&Expression>, span: Span) {
        let ExpressionKind::Index { object, index, .. } = &target.kind else {
            return;
        };
        if matches!(index.kind, ExpressionKind::StringLiteral(_)) {
            return;
        }
        let Some(object_type) = self.static_type_for_expression(object) else {
            return;
        };
        let Some(object_type_value) = self.types.get(object_type).cloned() else {
            return;
        };
        match object_type_value {
            StaticType::Array(element) => {
                if let Some(value) = value {
                    self.check_expression_assignable(
                        Some(element),
                        value,
                        value.span,
                        "assignment-type-mismatch",
                        "indexed assignment",
                    );
                }
            }
            StaticType::ReadonlyArray(_) => {
                self.report_operator_protocol(span, "IndexWritable", "set");
            }
            StaticType::Tuple(elements) => {
                let Some(value) = value else {
                    return;
                };
                let expected = self.tuple_index_type(&elements, index);
                if let Some(expected) = expected {
                    self.check_expression_assignable(
                        Some(expected),
                        value,
                        value.span,
                        "assignment-type-mismatch",
                        "indexed assignment",
                    );
                }
            }
            StaticType::ReadonlyTuple(_) => {
                self.report_operator_protocol(span, "IndexWritable", "set");
            }
            StaticType::String => {
                self.report_operator_protocol(span, "IndexWritable", "set");
            }
            StaticType::Unknown | StaticType::Never => {}
            _ => {
                if !self.protocol_method_available(object_type, "IndexWritable", "set") {
                    self.report_operator_protocol(span, "IndexWritable", "set");
                    return;
                }
                if !self.protocol_method_returns_void(object_type, "IndexWritable", "set") {
                    self.report_operator_protocol(span, "IndexWritable", "set");
                    return;
                }
                if let Some(expected) =
                    self.protocol_method_parameter_type(object_type, "IndexWritable", "set", 0)
                {
                    self.check_expression_assignable(
                        Some(expected),
                        index,
                        index.span,
                        "argument-type",
                        "index",
                    );
                }
                if let Some(value) = value {
                    if let Some(expected) =
                        self.protocol_method_parameter_type(object_type, "IndexWritable", "set", 1)
                    {
                        self.check_expression_assignable(
                            Some(expected),
                            value,
                            value.span,
                            "assignment-type-mismatch",
                            "indexed assignment",
                        );
                    }
                }
            }
        }
    }

    fn check_compound_assignment(
        &mut self,
        target: &Expression,
        value: &Expression,
        operator: AssignmentOperator,
        span: Span,
    ) {
        let Some(binary) = compound_assignment_binary_operator(operator) else {
            if matches!(
                operator,
                AssignmentOperator::LogicalAndAssign | AssignmentOperator::LogicalOrAssign
            ) {
                let target_type = self.static_type_for_expression(target);
                let value_type = self.static_type_for_expression(value);
                let invalid_target = !target_type.is_some_and(|type_id| {
                    matches!(self.types.get(type_id), Some(StaticType::Boolean))
                });
                let invalid_value = !value_type.is_some_and(|type_id| {
                    matches!(self.types.get(type_id), Some(StaticType::Boolean))
                });
                if (invalid_target || invalid_value)
                    && self.reported_operator_errors.insert((span.start, span.end))
                {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "logical-operand-type",
                        "logical assignment operators require Boolean operands",
                    ));
                }
            }
            self.check_index_write(target, Some(value), span);
            return;
        };
        match self.binary_operator_resolution(target, value, binary) {
            OperatorTypeResolution::Known(result_type) => {
                if let Some(storage_type) = self.assignment_target_type(target) {
                    if !self.static_types_compatible(storage_type, result_type) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            span,
                            "assignment-type-mismatch",
                            format!(
                                "compound assignment writes `{}` into storage of type `{}`",
                                self.display_static_type(result_type),
                                self.display_static_type(storage_type)
                            ),
                        ));
                    }
                }
            }
            OperatorTypeResolution::Unsupported => {
                let Some((protocol, method)) = binary_operator_protocol(binary) else {
                    return;
                };
                self.report_operator_protocol(span, protocol, method);
            }
            OperatorTypeResolution::Unknown => {}
        }
        self.check_index_write(target, Some(value), span);
    }

    fn update_operation_resolution(
        &mut self,
        operand: &Expression,
        operator: UpdateOperator,
    ) -> OperatorTypeResolution {
        let one = Expression {
            span: operand.span,
            kind: ExpressionKind::NumberLiteral("1".to_owned()),
        };
        let binary = match operator {
            UpdateOperator::Increment => BinaryOperator::Add,
            UpdateOperator::Decrement => BinaryOperator::Subtract,
        };
        self.binary_operator_resolution(operand, &one, binary)
    }

    fn check_update_operator(
        &mut self,
        operand: &Expression,
        operator: UpdateOperator,
        span: Span,
    ) {
        match self.update_operation_resolution(operand, operator) {
            OperatorTypeResolution::Known(new_type) => {
                if let Some(storage_type) = self.assignment_target_type(operand) {
                    if !self.static_types_compatible(storage_type, new_type) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            span,
                            "assignment-type-mismatch",
                            format!(
                                "update writes `{}` into storage of type `{}`",
                                self.display_static_type(new_type),
                                self.display_static_type(storage_type)
                            ),
                        ));
                    }
                }
            }
            OperatorTypeResolution::Unsupported => {
                let binary = match operator {
                    UpdateOperator::Increment => BinaryOperator::Add,
                    UpdateOperator::Decrement => BinaryOperator::Subtract,
                };
                if let Some((protocol, method)) = binary_operator_protocol(binary) {
                    self.report_operator_protocol(span, protocol, method);
                }
            }
            OperatorTypeResolution::Unknown => {}
        }
        self.check_index_write(operand, None, span);
    }

    fn conversion_result_type(&self, name: &str) -> Option<StaticType> {
        let canonical = self
            .lookup_type_binding(name)
            .and_then(|binding| binding.canonical)
            .unwrap_or_else(|| name.to_owned());
        Some(match canonical.as_str() {
            "Number" => StaticType::Number,
            "String" => StaticType::String,
            "Boolean" => StaticType::Boolean,
            "BigInt" => StaticType::BigInt,
            "Symbol" => StaticType::Symbol,
            _ => return None,
        })
    }

    fn value_class_name(&self, name: &str) -> Option<String> {
        if self.class_definitions.contains(name) {
            return Some(name.to_owned());
        }
        let binding = self.lookup(name)?;
        if !binding.constructible {
            return None;
        }
        let canonical = self
            .lookup_type_binding(name)
            .and_then(|binding| binding.canonical)?;
        is_standard_class(&canonical).then_some(canonical)
    }

    fn declare_function(&mut self, function: &FunctionDeclaration) {
        if function.name.name.is_empty() {
            return;
        }

        let existing_kind = self
            .scopes
            .last()
            .and_then(|scope| scope.values.get(&function.name.name))
            .map(|binding| binding.kind);
        if existing_kind != Some(BindingKind::Function)
            && !self.declare(&function.name, BindingKind::Function, true)
        {
            return;
        }
        let signature = function_signature(&function.parameters);
        let name = function.name.name.clone();
        let duplicate = {
            let scope = self.scopes.last_mut().expect("scope exists");
            let signatures = scope.function_overloads.entry(name.clone()).or_default();
            if signatures.contains(&signature) {
                true
            } else {
                signatures.push(signature);
                false
            }
        };
        self.scopes
            .last_mut()
            .expect("scope exists")
            .function_contracts
            .entry(name.clone())
            .or_default()
            .push(callable_contract(
                function.span,
                MemberAccess::Public,
                &function.type_parameters,
                &function.parameters,
                function.return_type.as_ref(),
                false,
                function.is_async,
                false,
            ));

        if duplicate {
            self.diagnostics.push(Diagnostic::error(
                function.name.span,
                format!(
                    "duplicate function overload `{}` with the same parameter signature",
                    name
                ),
            ));
        }
    }

    fn declare_binding_pattern(
        &mut self,
        pattern: &BindingPattern,
        kind: BindingKind,
        initialized: bool,
    ) {
        match pattern {
            BindingPattern::Identifier(identifier) => {
                self.declare(identifier, kind, initialized);
            }
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding { pattern, .. } => {
                            self.declare_binding_pattern(pattern, kind, initialized);
                        }
                        ArrayBindingElement::Hole(_) => {}
                        ArrayBindingElement::Rest(rest) => {
                            self.declare_binding_pattern(&rest.pattern, kind, initialized);
                        }
                    }
                }
            }
        }
    }

    fn initialize_binding_pattern(&mut self, pattern: &BindingPattern) {
        match pattern {
            BindingPattern::Identifier(identifier) => {
                self.initialize_binding(&identifier.name);
            }
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding { pattern, .. } => {
                            self.initialize_binding_pattern(pattern);
                        }
                        ArrayBindingElement::Hole(_) => {}
                        ArrayBindingElement::Rest(rest) => {
                            self.initialize_binding_pattern(&rest.pattern);
                        }
                    }
                }
            }
        }
    }

    fn resolve_binding_pattern_defaults(&mut self, pattern: &BindingPattern) {
        let BindingPattern::Array(array) = pattern else {
            return;
        };
        for element in &array.elements {
            match element {
                ArrayBindingElement::Binding {
                    pattern,
                    default_value,
                    ..
                } => {
                    self.resolve_binding_pattern_defaults(pattern);
                    if let Some(default_value) = default_value {
                        self.resolve_expression(default_value);
                    }
                }
                ArrayBindingElement::Hole(_) => {}
                ArrayBindingElement::Rest(rest) => {
                    self.resolve_binding_pattern_defaults(&rest.pattern);
                }
            }
        }
    }

    fn initialize_binding(&mut self, name: &str) {
        if let Some(binding) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.values.get_mut(name))
        {
            binding.initialized = true;
        }
    }

    fn initialize_binding_if_kind(&mut self, name: &Identifier, kind: BindingKind) {
        if let Some(binding) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.values.get_mut(&name.name))
        {
            if binding.kind == kind {
                binding.initialized = true;
            }
        }
    }

    fn ensure_declared_initialized(&mut self, name: &Identifier, kind: BindingKind) {
        if self.current_scope_contains(&name.name) {
            self.initialize_binding(&name.name);
        } else {
            self.declare(name, kind, true);
        }
    }

    fn declare_type_parameters(&mut self, type_parameters: &[TypeParameter]) {
        let scope = self.scopes.last_mut().expect("scope exists");
        for parameter in type_parameters {
            scope.type_parameters.insert(parameter.name.name.clone());
        }
    }

    fn is_type_parameter(&self, name: &str) -> bool {
        self.scopes
            .iter()
            .rev()
            .any(|scope| scope.type_parameters.contains(name))
            || self
                .inferred_types
                .iter()
                .rev()
                .any(|scope| scope.contains(name))
    }

    fn lookup_type_binding(&self, name: &str) -> Option<TypeBinding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.types.get(name).cloned())
            .or_else(|| self.qualified_types.get(name).cloned())
    }

    fn canonical_std_type_name(&self, name: &EntityName) -> Option<&'static str> {
        match name.segments.as_slice() {
            [identifier] => {
                let canonical = self
                    .lookup_type_binding(&identifier.name)
                    .and_then(|binding| binding.canonical)?;
                stdlib::export_by_name(&canonical)
                    .map(|export| export.name)
                    .or_else(|| {
                        BUILTIN_TYPES
                            .iter()
                            .find(|(name, _, _)| *name == canonical)
                            .map(|(name, _, _)| *name)
                    })
            }
            [namespace, member] => {
                let namespace = self.std_namespaces.get(&namespace.name)?;
                namespace
                    .exports
                    .iter()
                    .find(|export| export.name == member.name && export.has_type())
                    .map(|export| export.name)
            }
            _ => None,
        }
    }

    fn std_value_name(&self, expression: &Expression) -> Option<&'static str> {
        let identifier = direct_identifier(expression)?;
        let canonical = self
            .lookup_type_binding(&identifier.name)
            .and_then(|binding| binding.canonical)?;
        stdlib::export_by_name(&canonical)
            .filter(|export| export.has_value())
            .map(|export| export.name)
    }

    fn lookup_type_name(&self, name: &str) -> bool {
        self.lookup_type_binding(name).is_some()
    }

    fn resolve_type_parameters(&mut self, type_parameters: &[TypeParameter]) {
        self.declare_type_parameters(type_parameters);
        for parameter in type_parameters {
            if let Some(constraint) = &parameter.constraint {
                self.resolve_type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.resolve_type_node(default);
            }
        }
    }

    fn resolve_type_node(&mut self, type_node: &TypeNode) {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                for argument in arguments {
                    self.resolve_type_node(argument);
                }
                self.check_type_reference(name, arguments);
            }
            TypeNodeKind::Qualified { name, arguments } => {
                for argument in arguments {
                    self.resolve_type_node(argument);
                }
                let Some(first) = name.segments.first() else {
                    return;
                };
                if let Some(alias) = self.import_type_query_aliases.get(&first.name).cloned() {
                    if let TypeNodeKind::TypeQuery(query) = &alias.type_node.kind {
                        if matches!(query.operand, TypeQueryOperand::Import(_)) {
                            return;
                        }
                    }
                }
                let qualified = name
                    .segments
                    .iter()
                    .map(|segment| segment.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                if let Some(namespace) = self.std_namespaces.get(&first.name).cloned() {
                    self.check_std_namespace_type_access(
                        &namespace,
                        &name.segments,
                        arguments.len(),
                    );
                    return;
                }
                if let Some(binding) = self.qualified_types.get(&qualified).cloned() {
                    self.check_qualified_type_visibility(
                        &qualified,
                        name.segments
                            .last()
                            .map_or(first.span, |segment| segment.span),
                    );
                    if let Some(arity) = binding
                        .arity
                        .filter(|arity| !arity.accepts(arguments.len()))
                    {
                        let expected = if arity.required == arity.total {
                            format!("{}", arity.total)
                        } else {
                            format!("{} to {}", arity.required, arity.total)
                        };
                        self.diagnostics.push(Diagnostic::error_with_code(
                            name.segments
                                .last()
                                .map_or(first.span, |segment| segment.span),
                            "type-argument-count",
                            format!(
                                "type `{qualified}` expects {expected} type argument(s), but {} were provided",
                                arguments.len()
                            ),
                        ));
                    }
                    return;
                }
                if self
                    .qualified_type_exports
                    .keys()
                    .any(|path| qualified.starts_with(&format!("{path}.")))
                {
                    self.check_qualified_type_visibility(
                        &qualified,
                        name.segments
                            .last()
                            .map_or(first.span, |segment| segment.span),
                    );
                }
                let first_binding = self.lookup_type_binding(&first.name);
                let known_namespace = first_binding
                    .as_ref()
                    .is_some_and(|binding| binding.kind == TypeBindingKind::Namespace);
                let known_import = first_binding
                    .as_ref()
                    .is_some_and(|binding| binding.kind == TypeBindingKind::Import);
                let enum_owner = first_binding
                    .as_ref()
                    .is_some_and(|binding| binding.kind == TypeBindingKind::Enum);
                if enum_owner && name.segments.len() == 2 {
                    let member = &name.segments[1];
                    if self
                        .enums
                        .get(&first.name)
                        .is_some_and(|info| info.members.contains(&member.name))
                    {
                        return;
                    }
                    self.diagnostics.push(Diagnostic::error_with_code(
                        member.span,
                        "unknown-enum-member",
                        format!("enum `{}` has no member `{}`", first.name, member.name),
                    ));
                    return;
                }
                if known_import {
                    return;
                }
                if known_namespace {
                    self.unknown_type(
                        &qualified,
                        name.segments.last().map_or(first.span, |s| s.span),
                    );
                } else {
                    self.unknown_type(&first.name, first.span);
                }
            }
            TypeNodeKind::Infer { constraint, .. } => {
                if let Some(constraint) = constraint {
                    self.resolve_type_node(constraint);
                }
            }
            TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) => {}
            TypeNodeKind::TypeQuery(query) => match &query.operand {
                TypeQueryOperand::Import(_) => {}
                TypeQueryOperand::EntityName(name) => {
                    let Some(first) = name.segments.first() else {
                        return;
                    };
                    if self.lookup(&first.name).is_none() {
                        if self.is_type_parameter(&first.name) {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                first.span,
                                "type-parameter-as-value",
                                format!(
                                    "type parameter `{}` cannot be used in a `typeof` type query",
                                    first.name
                                ),
                            ));
                        } else {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                first.span,
                                "unknown-name",
                                format!("cannot find name `{}`", first.name),
                            ));
                        }
                    }
                }
            },
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => self.resolve_type_node(inner),
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.resolve_type_node(object_type);
                self.resolve_type_node(index_type);
            }
            TypeNodeKind::Tuple(elements) => {
                for element in elements {
                    self.resolve_type_node(element);
                }
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => self.resolve_type_node(type_node),
            TypeNodeKind::Function(function) => {
                self.push_scope();
                self.resolve_type_parameters(&function.type_parameters);
                for parameter in &function.parameters {
                    self.resolve_type_node(&parameter.type_node);
                }
                self.resolve_type_node(&function.type_node);
                self.pop_scope();
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                self.resolve_type_node(check_type);
                let inferred = inferred_type_names(extends_type);
                self.resolve_type_node(extends_type);
                self.inferred_types.push(inferred);
                self.resolve_type_node(true_type);
                self.inferred_types.pop();
                self.resolve_type_node(false_type);
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.resolve_type_node(left);
                self.resolve_type_node(right);
            }
            TypeNodeKind::Object(object) => {
                for member in &object.members {
                    match &member.kind {
                        TypeMemberKind::Property(property) => {
                            self.resolve_type_node(&property.type_node);
                        }
                        TypeMemberKind::Method(method)
                        | TypeMemberKind::Getter(method)
                        | TypeMemberKind::Setter(method) => {
                            self.push_scope();
                            self.resolve_type_parameters(&method.type_parameters);
                            for parameter in &method.parameters {
                                self.resolve_type_node(&parameter.type_node);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.resolve_type_node(return_type);
                            }
                            self.pop_scope();
                        }
                        TypeMemberKind::CallSignature(signature)
                        | TypeMemberKind::ConstructSignature(signature) => {
                            self.resolve_type_function(signature);
                        }
                        TypeMemberKind::IndexSignature(signature) => {
                            self.resolve_type_node(&signature.parameter_type);
                            self.resolve_type_node(&signature.type_node);
                        }
                    }
                }
            }
            TypeNodeKind::Mapped(mapped) => {
                self.resolve_type_node(&mapped.constraint);
                self.push_scope();
                self.scopes
                    .last_mut()
                    .expect("scope exists")
                    .type_parameters
                    .insert(mapped.type_parameter.name.clone());
                if let Some(name_type) = &mapped.name_type {
                    self.resolve_type_node(name_type);
                }
                self.resolve_type_node(&mapped.value_type);
                self.pop_scope();
            }
            TypeNodeKind::TemplateLiteral(template) => {
                for type_node in &template.types {
                    self.resolve_type_node(type_node);
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.resolve_type_node(&match_expression.subject);
                for arm in &match_expression.arms {
                    let inferred = inferred_type_names(&arm.pattern);
                    self.resolve_type_node(&arm.pattern);
                    self.inferred_types.push(inferred);
                    if let Some(guard) = &arm.guard {
                        self.resolve_type_node(guard);
                    }
                    match &arm.body {
                        TypeMatchArmBody::Type(type_node) => self.resolve_type_node(type_node),
                        TypeMatchArmBody::Block(block) => {
                            for statement in &block.statements {
                                match statement {
                                    TypeMatchBlockStatement::Yield { type_node, .. }
                                    | TypeMatchBlockStatement::Return { type_node, .. }
                                    | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                        self.resolve_type_node(type_node);
                                    }
                                }
                            }
                        }
                    }
                    self.inferred_types.pop();
                }
                self.check_type_match_exhaustiveness(match_expression);
            }
        }
    }

    fn resolve_type_function(&mut self, function: &TypeFunction) {
        self.push_scope();
        self.resolve_type_parameters(&function.type_parameters);
        for parameter in &function.parameters {
            self.resolve_type_node(&parameter.type_node);
        }
        self.resolve_type_node(&function.type_node);
        self.pop_scope();
    }

    fn check_type_reference(&mut self, name: &Identifier, arguments: &[TypeNode]) {
        let argument_count = arguments.len();
        if self.is_type_parameter(&name.name) {
            if argument_count != 0 {
                self.diagnostics.push(Diagnostic::error_with_code(
                    name.span,
                    "type-argument-count",
                    format!(
                        "type parameter `{}` cannot receive type arguments",
                        name.name
                    ),
                ));
            }
            return;
        }

        let Some(binding) = self.lookup_type_binding(&name.name) else {
            if self.import_type_query_aliases.contains_key(&name.name) {
                return;
            }
            self.unknown_type(&name.name, name.span);
            return;
        };
        if let Some(arity) = binding.arity.filter(|arity| !arity.accepts(argument_count)) {
            let expected = if arity.required == arity.total {
                format!("{}", arity.total)
            } else {
                format!("{} to {}", arity.required, arity.total)
            };
            self.diagnostics.push(Diagnostic::error_with_code(
                name.span,
                "type-argument-count",
                format!(
                    "type `{}` expects {} type argument(s), but {} were provided",
                    name.name, expected, argument_count
                ),
            ));
        }
        if let Some(parameters) = self.lookup_generic_type_parameters(&name.name) {
            self.check_type_argument_constraints(&name.name, &parameters, arguments);
        }
    }

    fn check_type_argument_constraints(
        &mut self,
        type_name: &str,
        parameters: &[TypeParameter],
        arguments: &[TypeNode],
    ) {
        for (parameter, argument) in parameters.iter().zip(arguments) {
            let Some(constraint) = &parameter.constraint else {
                continue;
            };
            let Some(constraint_type) = self.static_type_for_annotation(constraint) else {
                continue;
            };
            let Some(argument_type) = self.static_type_for_annotation(argument) else {
                continue;
            };
            if self.static_types_compatible(constraint_type, argument_type) {
                continue;
            }
            self.diagnostics.push(Diagnostic::error_with_code(
                argument.span,
                "type-argument-constraint",
                format!(
                    "type argument `{}` does not satisfy constraint `{}` for type parameter `{}` of `{type_name}`",
                    self.display_static_type(argument_type),
                    self.display_static_type(constraint_type),
                    parameter.name.name
                ),
            ));
        }
    }

    fn check_std_namespace_type_access(
        &mut self,
        namespace: &StdNamespaceImport,
        segments: &[Identifier],
        argument_count: usize,
    ) {
        let Some(first) = segments.first() else {
            return;
        };
        let qualified = segments
            .iter()
            .map(|segment| segment.name.as_str())
            .collect::<Vec<_>>()
            .join(".");
        if segments.len() != 2 {
            self.unknown_type(
                &qualified,
                segments.last().map_or(first.span, |segment| segment.span),
            );
            return;
        }

        let member = &segments[1];
        let Some(export) = namespace
            .exports
            .iter()
            .find(|export| export.name == member.name)
        else {
            self.diagnostics.push(Diagnostic::error_with_code(
                member.span,
                "unknown-std-export",
                format!(
                    "standard module `{}` does not export `{}`",
                    namespace.specifier, member.name
                ),
            ));
            return;
        };
        if export.kind == stdlib::StdExportKind::Value {
            self.diagnostics.push(Diagnostic::error_with_code(
                member.span,
                "std-value-only-type-access",
                format!(
                    "`{}` is a value-only export of `{}` and cannot be used as a type",
                    member.name, namespace.specifier
                ),
            ));
            return;
        }

        let arity = export
            .type_arguments
            .map(|(required, total)| TypeArity { required, total })
            .unwrap_or(TypeArity {
                required: 0,
                total: 0,
            });
        if arity.accepts(argument_count) {
            return;
        }
        let expected = if arity.required == arity.total {
            format!("{}", arity.total)
        } else {
            format!("{} to {}", arity.required, arity.total)
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            member.span,
            "type-argument-count",
            format!(
                "type `{qualified}` expects {expected} type argument(s), but {argument_count} were provided"
            ),
        ));
    }

    fn unknown_type(&mut self, name: &str, span: Span) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "unknown-type",
            format!("cannot find type name `{name}`"),
        ));
    }

    fn check_qualified_type_visibility(&mut self, qualified: &str, span: Span) {
        let mut prefix = String::new();
        for segment in qualified.split('.') {
            prefix = join_namespace_path(&prefix, segment);
            if self.qualified_type_exports.get(&prefix) == Some(&false)
                && !self.inside_namespace(&prefix)
            {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "namespace-member-not-exported",
                    format!("namespace member `{prefix}` is not exported"),
                ));
                return;
            }
        }
    }

    fn inside_namespace(&self, namespace: &str) -> bool {
        let current = self.namespace_path.join(".");
        current == namespace || current.starts_with(&format!("{namespace}."))
    }

    fn lookup(&self, name: &str) -> Option<Binding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.values.get(name).copied())
    }

    fn check_binding_initialized(&mut self, identifier: &Identifier, binding: Binding) {
        if binding.initialized || self.binding_access_is_deferred(binding.scope_id) {
            return;
        }
        self.diagnostics.push(Diagnostic::error(
            identifier.span,
            format!(
                "cannot access `{}` before its declaration (temporal dead zone)",
                identifier.name
            ),
        ));
    }

    fn binding_access_is_deferred(&self, binding_scope_id: usize) -> bool {
        let mut passed_binding_scope = false;
        for scope in &self.scopes {
            if scope.id == binding_scope_id {
                passed_binding_scope = true;
                continue;
            }
            if passed_binding_scope && scope.is_function_boundary {
                return true;
            }
        }
        false
    }

    fn resolve_identifier(&mut self, identifier: &Identifier) {
        if let Some(binding) = self.lookup(&identifier.name) {
            self.check_binding_initialized(identifier, binding);
        } else if self.type_only_import_names.contains(&identifier.name) {
            self.diagnostics.push(Diagnostic::error_with_code(
                identifier.span,
                "type-only-import-value",
                format!(
                    "`{}` is a type-only import and cannot be used as a value",
                    identifier.name
                ),
            ));
        } else if self.is_type_parameter(&identifier.name) {
            self.diagnostics.push(Diagnostic::error(
                identifier.span,
                format!(
                    "type parameter `{}` cannot be used as a value",
                    identifier.name
                ),
            ));
        } else if self.conditional_function_unavailable(&identifier.name) {
            self.report_conditional_function_unavailable(identifier.span, &identifier.name);
        } else {
            self.diagnostics.push(Diagnostic::error(
                identifier.span,
                format!("cannot find name `{}`", identifier.name),
            ));
        }
    }

    fn resolve_direct_callee(&mut self, callee: &Expression, is_new: bool) -> bool {
        let Some(identifier) = direct_identifier(callee) else {
            return false;
        };

        if let Some(binding) = self.lookup(&identifier.name) {
            self.check_binding_initialized(identifier, binding);
            let has_construct_signature = is_new
                && self
                    .binding_static_type(binding)
                    .is_some_and(|static_type| match static_type {
                        StaticType::Function { signatures } => {
                            signatures.iter().any(|signature| signature.is_construct)
                        }
                        StaticType::Interface(name) => self
                            .interfaces
                            .get(&name)
                            .is_some_and(|contract| !contract.construct_signatures.is_empty()),
                        StaticType::GenericInterface { name, .. } => self
                            .interfaces
                            .get(&name)
                            .is_some_and(|contract| !contract.construct_signatures.is_empty()),
                        _ => false,
                    });
            if is_new
                && binding.kind != BindingKind::Class
                && !binding.constructible
                && !has_construct_signature
                && binding.kind == BindingKind::Function
            {
                self.diagnostics.push(Diagnostic::error(
                    identifier.span,
                    format!(
                        "cannot construct ordinary function `{}`; ordinary functions are not constructors",
                        identifier.name
                    ),
                ));
            } else if is_new
                && binding.kind != BindingKind::Class
                && !binding.constructible
                && !has_construct_signature
            {
                self.diagnostics.push(Diagnostic::error_with_code(
                    identifier.span,
                    "not-constructible",
                    format!(
                        "value `{}` does not have a construct signature",
                        identifier.name
                    ),
                ));
            }
            if binding.kind == BindingKind::Class {
                self.check_constructor_access(&identifier.name, false, identifier.span);
            } else if let Some(owner) = self.binding_constructor_owner(binding) {
                self.check_constructor_access(&owner, false, identifier.span);
            }
            return true;
        }

        if self.is_type_parameter(&identifier.name) {
            let use_site = if is_new {
                "as a constructor"
            } else {
                "as a value"
            };
            self.diagnostics.push(Diagnostic::error(
                identifier.span,
                format!(
                    "type parameter `{}` cannot be used {}",
                    identifier.name, use_site
                ),
            ));
            return true;
        }

        if self.conditional_function_unavailable(&identifier.name) {
            self.report_conditional_function_unavailable(identifier.span, &identifier.name);
            return true;
        }

        false
    }

    fn conditional_function_name(&self, name: &str) -> String {
        if self.namespace_path.is_empty() {
            name.to_owned()
        } else {
            format!("{}.{name}", self.namespace_path.join("."))
        }
    }

    fn conditional_function_unavailable(&self, name: &str) -> bool {
        self.unavailable_functions
            .contains(&self.conditional_function_name(name))
    }

    fn report_conditional_function_unavailable(&mut self, span: Span, name: &str) {
        let name = self.conditional_function_name(name);
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "conditional-implementation-unavailable",
            format!(
                "no conditional implementation of `{name}` is available for target `{}`",
                self.target
            ),
        ));
    }

    fn lookup_function_contracts(&self, name: &str) -> Option<Vec<CallableContract>> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.function_contracts.get(name).cloned())
    }

    fn callable_contracts_for_callee(
        &mut self,
        callee: &Expression,
        is_new: bool,
    ) -> Option<Vec<CallableContract>> {
        if let Some(identifier) = direct_identifier(callee) {
            if is_new || self.class_definitions.contains(&identifier.name) {
                if let Some(info) = self.classes.get(&identifier.name) {
                    if !info.constructors.is_empty() {
                        return Some(info.constructors.clone());
                    }
                }
            }
            if !is_new {
                return self.lookup_function_contracts(&identifier.name);
            }
            return None;
        }

        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return None;
        };
        let receiver = self.known_receiver(object)?;
        let class_parameter_count = self
            .classes
            .get(&receiver.class_name)
            .map(|info| info.type_parameters.len())
            .unwrap_or(0);
        if class_parameter_count != 0 && receiver.class_arguments.len() != class_parameter_count {
            return None;
        }
        self.method_contracts(
            &receiver.class_name,
            &property.name,
            receiver.is_static,
            &mut HashSet::new(),
        )
    }

    fn contextual_callback_function_type(
        &mut self,
        callee: &Expression,
        argument_index: usize,
        is_new: bool,
        arguments: &[CallArgument],
        type_arguments: &[TypeNode],
    ) -> Option<usize> {
        if let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        {
            if let Some((value, error)) = self.promise_receiver(object) {
                let parameter = match (property.name.as_str(), argument_index) {
                    ("then", 0) => Some(value),
                    ("then", 1) | ("catch", 0) => Some(error),
                    ("finally", 0) => None,
                    _ => return None,
                };
                let unknown = self.intern_type(StaticType::Unknown);
                let parameters = parameter
                    .map(|type_id| StaticFunctionParameter {
                        type_id,
                        optional: false,
                        is_rest: false,
                    })
                    .into_iter()
                    .collect();
                return Some(self.intern_type(StaticType::Function {
                    signatures: vec![StaticFunctionSignature {
                        parameters,
                        return_type: unknown,
                        is_construct: false,
                        constructor_owner: None,
                    }],
                }));
            }
        }
        let contracts = self.callable_contracts_for_callee(callee, is_new)?;
        let mut candidates = Vec::new();
        for contract in contracts {
            let Some(type_node) = contract
                .parameters
                .get(argument_index)
                .and_then(|parameter| parameter.type_node.as_ref())
            else {
                continue;
            };
            if function_type_signature(type_node).is_none() {
                continue;
            }
            let substitutions = self.contextual_callback_substitutions(
                callee,
                &contract,
                is_new,
                argument_index,
                arguments,
                type_arguments,
            );
            let Some(function_type) = self.static_type_for_annotation_inner(
                type_node,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            if !candidates.contains(&function_type) {
                candidates.push(function_type);
            }
        }
        (candidates.len() == 1).then(|| candidates[0])
    }

    fn contextual_callback_substitutions(
        &mut self,
        callee: &Expression,
        contract: &CallableContract,
        is_new: bool,
        argument_index: usize,
        arguments: &[CallArgument],
        type_arguments: &[TypeNode],
    ) -> HashMap<String, usize> {
        let mut parameters = if is_new {
            Vec::new()
        } else {
            contract.type_parameters.clone()
        };
        let mut base_substitutions = HashMap::new();
        if is_new {
            if let Some(identifier) = direct_identifier(callee) {
                if let Some(info) = self.classes.get(&identifier.name) {
                    for parameter in &info.type_parameters {
                        if parameters
                            .iter()
                            .any(|candidate| candidate.name.name == parameter.name.name)
                        {
                            continue;
                        }
                        parameters.push(parameter.clone());
                    }
                }
            }
            for parameter in &contract.type_parameters {
                if parameters
                    .iter()
                    .any(|candidate| candidate.name.name == parameter.name.name)
                {
                    continue;
                }
                parameters.push(parameter.clone());
            }
        } else if let ExpressionKind::Member { object, .. } = &callee.kind {
            if let Some(receiver) = self.known_receiver(object) {
                base_substitutions =
                    self.class_type_substitutions(&receiver.class_name, &receiver.class_arguments);
            }
        }

        let mut inference_contract = contract.clone();
        inference_contract.type_parameters = parameters.clone();
        let mut substitutions = self
            .call_substitutions(
                &inference_contract,
                type_arguments,
                arguments.get(..argument_index).unwrap_or_default(),
                &base_substitutions,
            )
            .unwrap_or(base_substitutions);
        for parameter in parameters {
            if substitutions.contains_key(&parameter.name.name) {
                continue;
            }
            let unknown = self.intern_type(StaticType::Unknown);
            substitutions.insert(parameter.name.name, unknown);
        }
        substitutions
    }

    fn resolve_call_argument_with_context(
        &mut self,
        callee: &Expression,
        argument: &CallArgument,
        argument_index: usize,
        is_new: bool,
        arguments: &[CallArgument],
        type_arguments: &[TypeNode],
    ) {
        match argument {
            CallArgument::Expression(expression) => {
                if let ExpressionKind::Arrow(arrow) = &expression.kind {
                    let contextual_function = self.contextual_callback_function_type(
                        callee,
                        argument_index,
                        is_new,
                        arguments,
                        type_arguments,
                    );
                    self.resolve_arrow(arrow, contextual_function);
                } else {
                    self.resolve_expression(expression);
                }
            }
            CallArgument::Spread(spread) => {
                self.resolve_expression(&spread.argument);
                self.check_spread_operand(spread);
            }
        }
    }

    fn check_generic_call_arguments(&mut self, callee: &Expression, type_arguments: &[TypeNode]) {
        if type_arguments.is_empty() {
            return;
        }
        let Some(identifier) = direct_identifier(callee) else {
            return;
        };
        let Some(binding) = self.lookup(&identifier.name) else {
            return;
        };
        let parameters = match binding.kind {
            BindingKind::Class => self
                .classes
                .get(&identifier.name)
                .map(|info| info.type_parameters.clone()),
            BindingKind::Function => return,
            _ => self.binding_constructor_owner(binding).and_then(|owner| {
                self.classes
                    .get(&owner)
                    .map(|info| info.type_parameters.clone())
            }),
        };
        if let Some(parameters) = parameters.filter(|parameters| !parameters.is_empty()) {
            self.check_type_argument_constraints(&identifier.name, &parameters, type_arguments);
        }
    }

    fn check_function_call_contracts(
        &mut self,
        label: &str,
        span: Span,
        contracts: &[CallableContract],
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
    ) {
        if contracts.is_empty() {
            return;
        }
        if self.has_non_exact_spread(arguments) {
            self.check_callable_sequence_spread_against_rest(
                label,
                contracts,
                type_arguments,
                arguments,
                &HashMap::new(),
            );
            let mut accepted = false;
            let mut first_inference_failure = None;
            for contract in contracts {
                match self.call_substitutions(contract, type_arguments, arguments, &HashMap::new())
                {
                    Ok(_) => {
                        accepted = true;
                        break;
                    }
                    Err(
                        failure @ (CallInferenceFailure::Conflict { .. }
                        | CallInferenceFailure::Constraint { .. }
                        | CallInferenceFailure::Unresolved { .. }),
                    ) => {
                        if first_inference_failure.is_none() {
                            first_inference_failure = Some(failure);
                        }
                    }
                    Err(CallInferenceFailure::Argument { .. }) => {}
                }
            }
            if !accepted {
                if let Some(failure) = first_inference_failure {
                    self.report_call_inference_failure(span, label, failure);
                }
            }
            return;
        }

        let argument_count = self
            .expanded_argument_types(arguments)
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure.is_some());
        let mut count_matched = false;
        let mut type_arity_matched = type_arguments.is_empty();
        let mut explicit_type_arguments_valid = type_arguments.is_empty();
        let mut first_constraint_failure = None;
        let mut first_inference_failure = None;
        let mut candidates = Vec::new();

        for (index, contract) in contracts.iter().enumerate() {
            if !Self::callable_accepts_argument_count(contract, argument_count) {
                continue;
            }
            count_matched = true;
            if !type_arguments.is_empty()
                && !type_parameter_arity(&contract.type_parameters).accepts(type_arguments.len())
            {
                continue;
            }
            type_arity_matched = true;
            if !type_arguments.is_empty() {
                if let Some(failure) = self.contract_type_argument_constraint_failure(
                    contract,
                    type_arguments,
                    &HashMap::new(),
                ) {
                    if first_constraint_failure.is_none() {
                        first_constraint_failure = Some(failure);
                    }
                    continue;
                }
            }
            explicit_type_arguments_valid = true;
            match self.call_substitutions(contract, type_arguments, arguments, &HashMap::new()) {
                Ok(substitutions) => candidates.push((index, substitutions)),
                Err(error) => {
                    if first_inference_failure.is_none() {
                        first_inference_failure = Some(error);
                    }
                }
            }
        }

        if !count_matched {
            let minimum = contracts
                .iter()
                .map(required_callable_parameter_count)
                .min()
                .unwrap_or(0);
            let maximum = contracts
                .iter()
                .map(maximum_callable_parameter_count)
                .reduce(|left, right| match (left, right) {
                    (Some(left), Some(right)) => Some(left.max(right)),
                    _ => None,
                })
                .flatten();
            let expected = match maximum {
                Some(maximum) if maximum == minimum => format!("{minimum}"),
                Some(maximum) => format!("{minimum} to {maximum}"),
                None => format!("at least {minimum}"),
            };
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "argument-count",
                format!(
                    "call to `{label}` expects {expected} argument(s), but {argument_count} were provided"
                ),
            ));
            return;
        }

        if candidates.is_empty() {
            if !type_arity_matched {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "type-argument-count",
                    format!(
                        "no overload of `{label}` accepts {} explicit type argument(s)",
                        type_arguments.len()
                    ),
                ));
            } else if !explicit_type_arguments_valid {
                if let Some((failure_span, actual, constraint, parameter)) =
                    first_constraint_failure
                {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        failure_span,
                        "type-argument-constraint",
                        format!(
                            "type argument `{}` does not satisfy constraint `{}` for type parameter `{parameter}` of `{label}`",
                            self.display_static_type(actual),
                            self.display_static_type(constraint)
                        ),
                    ));
                }
            } else if let Some(failure) = first_inference_failure {
                self.report_call_inference_failure(span, label, failure);
            } else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "argument-type",
                    format!("arguments do not match any overload of `{label}`"),
                ));
            }
            return;
        }

        let best = candidates
            .iter()
            .filter(|(candidate_index, candidate_substitutions)| {
                !candidates.iter().any(|(other_index, other_substitutions)| {
                    other_index != candidate_index
                        && self.contract_more_specific(
                            &contracts[*other_index],
                            other_substitutions,
                            &contracts[*candidate_index],
                            candidate_substitutions,
                        )
                })
            })
            .collect::<Vec<_>>();
        if best.len() != 1 {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "ambiguous-overload",
                format!(
                    "call to `{label}` is ambiguous between multiple equally specific overloads"
                ),
            ));
        }
    }

    fn check_implicit_generic_call(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
    ) {
        let Some(identifier) = direct_identifier(callee) else {
            return;
        };
        let Some(binding) = self.lookup(&identifier.name) else {
            return;
        };

        let class_name = if binding.kind == BindingKind::Class {
            identifier.name.clone()
        } else {
            let Some(owner) = self.binding_constructor_owner(binding) else {
                return;
            };
            owner
        };
        let Some(info) = self.classes.get(&class_name) else {
            return;
        };
        let parameters = info.type_parameters.clone();
        let contracts = info.constructors.clone();
        if contracts.is_empty() {
            return;
        }
        if !type_arguments.is_empty()
            && !type_parameter_arity(&parameters).accepts(type_arguments.len())
        {
            if self.reported_call_errors.insert((
                callee.span.start,
                callee.span.end,
                "type-argument-count",
            )) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    callee.span,
                    "type-argument-count",
                    format!(
                        "call to `{}` expects {} type argument(s), but {} were provided",
                        identifier.name,
                        parameters.len(),
                        type_arguments.len()
                    ),
                ));
            }
            return;
        }
        let argument_count = self
            .expanded_argument_types(arguments)
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure);
        let mut failure = None;
        let mut count_matched = false;
        for contract in &contracts {
            if !Self::callable_accepts_argument_count(contract, argument_count) {
                continue;
            }
            count_matched = true;
            let mut generic_parameters = parameters.clone();
            for parameter in &contract.type_parameters {
                if generic_parameters
                    .iter()
                    .any(|candidate| candidate.name.name == parameter.name.name)
                {
                    continue;
                }
                generic_parameters.push(parameter.clone());
            }
            let generic_names = generic_parameters
                .iter()
                .map(|parameter| parameter.name.name.clone())
                .collect::<HashSet<_>>();
            let mut inference_contract = contract.clone();
            inference_contract.type_parameters = generic_parameters;
            match self.call_substitutions(
                &inference_contract,
                type_arguments,
                arguments,
                &HashMap::new(),
            ) {
                Ok(substitutions) => {
                    if generic_names
                        .iter()
                        .all(|name| substitutions.contains_key(name))
                    {
                        return;
                    }
                    if failure.is_none() {
                        failure = generic_names.iter().find_map(|name| {
                            (!substitutions.contains_key(name)).then(|| {
                                CallInferenceFailure::Unresolved {
                                    parameter: name.clone(),
                                }
                            })
                        });
                    }
                }
                Err(error) => {
                    if failure.is_none() {
                        failure = Some(error);
                    }
                }
            }
        }

        if contracts.is_empty() || !count_matched {
            if arguments.is_empty() && contracts.is_empty() {
                return;
            }
            return;
        }
        let Some(failure) = failure else {
            return;
        };
        let key = (
            callee.span.start,
            callee.span.end,
            match failure {
                CallInferenceFailure::Constraint { .. } => "type-argument-constraint",
                _ => "generic-inference",
            },
        );
        if !self.reported_call_errors.insert(key) {
            return;
        }
        let label = identifier.name.clone();
        match failure {
            CallInferenceFailure::Conflict {
                parameter,
                first,
                second,
            } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    callee.span,
                    "generic-inference",
                    format!(
                        "cannot infer a unique type for `{parameter}` in call to `{label}`: `{}` and `{}` both constrain it",
                        self.display_static_type(first),
                        self.display_static_type(second)
                    ),
                ));
            }
            CallInferenceFailure::Constraint {
                parameter,
                argument,
                constraint,
            } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    callee.span,
                    "type-argument-constraint",
                    format!(
                        "inferred type `{}` does not satisfy constraint `{}` for type parameter `{parameter}` of `{label}`",
                        self.display_static_type(argument),
                        self.display_static_type(constraint)
                    ),
                ));
            }
            CallInferenceFailure::Argument {
                index,
                expected,
                actual,
            } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    callee.span,
                    "argument-type",
                    format!(
                        "argument {} of `{label}` expects `{}`, but received `{}`",
                        index + 1,
                        self.display_static_type(expected),
                        self.display_static_type(actual)
                    ),
                ));
            }
            CallInferenceFailure::Unresolved { parameter } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    callee.span,
                    "generic-inference",
                    format!(
                        "cannot infer type parameter `{parameter}` for call to `{label}`; provide explicit type arguments"
                    ),
                ));
            }
        }
    }

    fn report_call_inference_failure(
        &mut self,
        span: Span,
        label: &str,
        failure: CallInferenceFailure,
    ) {
        let code = match failure {
            CallInferenceFailure::Constraint { .. } => "type-argument-constraint",
            CallInferenceFailure::Argument { .. } => "argument-type",
            CallInferenceFailure::Conflict { .. } | CallInferenceFailure::Unresolved { .. } => {
                "generic-inference"
            }
        };
        if !self
            .reported_call_errors
            .insert((span.start, span.end, code))
        {
            return;
        }
        match failure {
            CallInferenceFailure::Conflict {
                parameter,
                first,
                second,
            } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "cannot infer a unique type for `{parameter}` in call to `{label}`: `{}` and `{}` both constrain it",
                        self.display_static_type(first),
                        self.display_static_type(second)
                    ),
                ));
            }
            CallInferenceFailure::Constraint {
                parameter,
                argument,
                constraint,
            } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "inferred type `{}` does not satisfy constraint `{}` for type parameter `{parameter}` of `{label}`",
                        self.display_static_type(argument),
                        self.display_static_type(constraint)
                    ),
                ));
            }
            CallInferenceFailure::Argument {
                index,
                expected,
                actual,
            } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "argument {} of `{label}` expects `{}`, but received `{}`",
                        index + 1,
                        self.display_static_type(expected),
                        self.display_static_type(actual)
                    ),
                ));
            }
            CallInferenceFailure::Unresolved { parameter } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "cannot infer type parameter `{parameter}` for call to `{label}`; provide explicit type arguments"
                    ),
                ));
            }
        }
    }

    fn check_call_argument_count(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        is_new: bool,
    ) {
        let Some(identifier) = direct_identifier(callee) else {
            return;
        };
        let Some(binding) = self.lookup(&identifier.name) else {
            return;
        };
        if is_new && binding.kind == BindingKind::Function {
            return;
        }
        if binding.kind == BindingKind::Function {
            if let Some(contracts) = self.lookup_function_contracts(&identifier.name) {
                self.check_function_call_contracts(
                    &identifier.name,
                    identifier.span,
                    &contracts,
                    type_arguments,
                    arguments,
                    trailing_closure,
                );
                return;
            }
        }
        if binding.kind != BindingKind::Class && self.binding_constructor_owner(binding).is_some() {
            return;
        }
        let signatures = match binding.kind {
            BindingKind::Class => self
                .classes
                .get(&identifier.name)
                .map(|info| info.constructor_signatures.clone())
                .filter(|signatures| !signatures.is_empty()),
            _ => None,
        };
        let Some(signatures) = signatures else {
            self.check_static_function_value_call(identifier, arguments, trailing_closure);
            return;
        };
        let type_parameter_names = self
            .classes
            .get(&identifier.name)
            .map(|info| {
                info.type_parameters
                    .iter()
                    .map(|parameter| parameter.name.name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if self.has_non_exact_spread(arguments) {
            self.check_sequence_spread_against_rest(
                &identifier.name,
                &signatures,
                &type_parameter_names,
                type_arguments,
                arguments,
            );
            return;
        }
        let argument_count = self
            .expanded_argument_types(arguments)
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure.is_some());
        let mut count_matched = false;
        let mut unknown = false;
        let mut mismatch = None;
        let mut accepted = Vec::new();
        for (index, signature) in signatures.iter().enumerate() {
            if !signature_accepts_argument_count(signature, argument_count) {
                continue;
            }
            count_matched = true;
            match self.signature_compatibility(signature, arguments, trailing_closure) {
                SignatureCompatibility::Accepted => accepted.push(index),
                SignatureCompatibility::Unknown => unknown = true,
                SignatureCompatibility::Mismatch(index) => mismatch = Some(index),
            }
        }
        if !accepted.is_empty() {
            let best = accepted
                .iter()
                .copied()
                .filter(|candidate| {
                    !accepted.iter().any(|other| {
                        other != candidate
                            && self.signature_more_specific_for_arguments(
                                &signatures[*other],
                                &signatures[*candidate],
                            )
                    })
                })
                .collect::<Vec<_>>();
            if best.len() != 1 {
                self.diagnostics.push(Diagnostic::error_with_code(
                    identifier.span,
                    "ambiguous-overload",
                    format!(
                        "call to `{}` is ambiguous between multiple equally specific overloads",
                        identifier.name
                    ),
                ));
            }
            return;
        }
        if count_matched && !unknown {
            if let Some(index) = mismatch {
                self.diagnostics.push(Diagnostic::error_with_code(
                    identifier.span,
                    "argument-type",
                    format!(
                        "argument {} does not match any overload of `{}`",
                        index + 1,
                        identifier.name
                    ),
                ));
                return;
            }
        }
        if count_matched {
            return;
        }

        let minimum = signatures
            .iter()
            .map(required_parameter_count)
            .min()
            .unwrap_or(0);
        let maximum = signatures
            .iter()
            .map(maximum_parameter_count)
            .reduce(|left, right| match (left, right) {
                (Some(left), Some(right)) => Some(left.max(right)),
                _ => None,
            })
            .flatten();
        let expected = match maximum {
            Some(maximum) if maximum == minimum => format!("{minimum}"),
            Some(maximum) => format!("{minimum} to {maximum}"),
            None => format!("at least {minimum}"),
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            identifier.span,
            "argument-count",
            format!(
                "call to `{}` expects {expected} argument(s), but {argument_count} were provided",
                identifier.name
            ),
        ));
    }

    fn check_sequence_spread_against_rest(
        &mut self,
        label: &str,
        signatures: &[FunctionSignature],
        type_parameter_names: &[String],
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
    ) {
        let Some((index, spread)) =
            arguments
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, argument)| match argument {
                    CallArgument::Spread(spread) => Some((index, spread)),
                    CallArgument::Expression(_) => None,
                })
        else {
            return;
        };
        if index + 1 != arguments.len() {
            return;
        }
        let SpreadExpansion::Sequence(actual) = self.spread_expansion(spread) else {
            return;
        };
        let mut has_rest = false;
        let mut unknown = false;
        for signature in signatures {
            let mut substitutions = HashMap::new();
            for (name, type_argument) in type_parameter_names.iter().zip(type_arguments) {
                let Some(type_id) = self.static_type_for_annotation(type_argument) else {
                    unknown = true;
                    continue;
                };
                substitutions.insert(name.clone(), type_id);
            }
            let Some(rest_index) = signature
                .parameters
                .iter()
                .position(|parameter| parameter.is_rest)
            else {
                continue;
            };
            if index < rest_index {
                continue;
            }
            has_rest = true;
            let Some(parameter) = signature.parameters.get(rest_index) else {
                continue;
            };
            let accepted = if substitutions.is_empty() {
                self.signature_parameter_accepts_static_type(parameter, actual)
            } else {
                self.rest_parameter_accepts_static_type_with_substitutions(
                    parameter,
                    actual,
                    &substitutions,
                )
            };
            match accepted {
                Some(true) => return,
                Some(false) => {}
                None => unknown = true,
            }
        }
        if !has_rest || unknown {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            spread.span,
            "argument-type",
            format!("spread argument does not match the rest parameter of `{label}`"),
        ));
    }

    fn rest_parameter_accepts_static_type_with_substitutions(
        &mut self,
        parameter: &ParameterSignature,
        actual: usize,
        substitutions: &HashMap<String, usize>,
    ) -> Option<bool> {
        let type_node = parameter.type_node.as_ref()?;
        let element = rest_element_type_node(type_node).unwrap_or(type_node);
        let expected =
            self.static_type_for_annotation_inner(element, substitutions, &mut HashSet::new())?;
        Some(self.static_types_compatible(expected, actual))
    }

    fn check_static_sequence_spread_against_rest(
        &mut self,
        label: &str,
        signatures: &[StaticFunctionSignature],
        arguments: &[CallArgument],
    ) {
        let Some((index, spread)) =
            arguments
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, argument)| match argument {
                    CallArgument::Spread(spread) => Some((index, spread)),
                    CallArgument::Expression(_) => None,
                })
        else {
            return;
        };
        if index + 1 != arguments.len() {
            return;
        }
        let SpreadExpansion::Sequence(actual) = self.spread_expansion(spread) else {
            return;
        };
        let mut has_rest = false;
        let mut unknown = false;
        for signature in signatures {
            let Some(rest_index) = signature
                .parameters
                .iter()
                .position(|parameter| parameter.is_rest)
            else {
                continue;
            };
            if index < rest_index {
                continue;
            }
            has_rest = true;
            match self.static_function_parameter_accepts_type(signature, index, actual) {
                Some(true) => return,
                Some(false) => {}
                None => unknown = true,
            }
        }
        if !has_rest || unknown {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            spread.span,
            "argument-type",
            format!("spread argument does not match the rest parameter of `{label}`"),
        ));
    }

    fn check_static_function_value_call(
        &mut self,
        identifier: &Identifier,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
    ) {
        let Some(type_id) = self
            .lookup(&identifier.name)
            .and_then(|binding| binding.type_id)
        else {
            return;
        };
        let signatures = match self.types.get(type_id).cloned() {
            Some(StaticType::Function { signatures }) => signatures,
            _ => return,
        };
        if signatures.is_empty() {
            return;
        }

        if self.has_non_exact_spread(arguments) {
            self.check_static_sequence_spread_against_rest(
                &identifier.name,
                &signatures,
                arguments,
            );
            return;
        }
        let expanded = self.expanded_argument_types(arguments);
        let argument_count = expanded.as_ref().map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure.is_some());
        let mut count_matched = false;
        let mut unknown = false;
        let mut accepted = false;
        let mut mismatch = false;
        for signature in &signatures {
            let minimum = signature
                .parameters
                .iter()
                .take_while(|parameter| !parameter.optional && !parameter.is_rest)
                .count();
            let maximum = static_function_maximum_arity(signature);
            if argument_count < minimum || maximum.is_some_and(|maximum| argument_count > maximum) {
                continue;
            }
            count_matched = true;
            let mut signature_unknown = false;
            let mut signature_mismatch = false;
            if let Some(expanded) = &expanded {
                for (index, actual) in expanded.iter().copied().enumerate() {
                    match self.static_function_parameter_accepts_type(signature, index, actual) {
                        Some(true) => {}
                        Some(false) | None => {
                            signature_mismatch = true;
                            break;
                        }
                    }
                }
            } else {
                for (index, argument) in arguments.iter().enumerate() {
                    let CallArgument::Expression(expression) = argument else {
                        signature_unknown = true;
                        continue;
                    };
                    let Some(parameter) = signature.parameters.get(index).or_else(|| {
                        signature
                            .parameters
                            .last()
                            .filter(|parameter| parameter.is_rest)
                    }) else {
                        signature_mismatch = true;
                        break;
                    };
                    let Some(actual) = self.static_type_for_expression(expression) else {
                        signature_unknown = true;
                        continue;
                    };
                    if parameter.optional
                        && matches!(self.types.get(actual), Some(StaticType::Undefined))
                    {
                        continue;
                    }
                    if !self.static_types_compatible(parameter.type_id, actual)
                        && !self.static_array_literal_accepts_type(parameter.type_id, expression)
                    {
                        signature_mismatch = true;
                        break;
                    }
                }
            }
            if !signature_mismatch {
                if let Some(closure) = trailing_closure {
                    let actual = self
                        .expression_static_types
                        .get(&(closure.span.start, closure.span.end))
                        .copied()
                        .or_else(|| self.arrow_function_static_type(closure, None));
                    let index = expanded.as_ref().map_or(arguments.len(), Vec::len);
                    let expected = signature.parameters.get(index).or_else(|| {
                        signature
                            .parameters
                            .last()
                            .filter(|parameter| parameter.is_rest)
                    });
                    match (expected, actual) {
                        (Some(expected), Some(actual)) => {
                            if !self.static_types_compatible(expected.type_id, actual) {
                                signature_mismatch = true;
                            }
                        }
                        (Some(_), None) => signature_unknown = true,
                        (None, _) => signature_mismatch = true,
                    }
                }
            }
            if signature_mismatch {
                mismatch = true;
            } else if signature_unknown {
                unknown = true;
            } else {
                accepted = true;
            }
        }
        if accepted {
            return;
        }
        if count_matched && !unknown {
            if mismatch {
                self.diagnostics.push(Diagnostic::error_with_code(
                    identifier.span,
                    "argument-type",
                    format!(
                        "arguments do not match any overload of `{}`",
                        identifier.name
                    ),
                ));
            }
            return;
        }
        if count_matched {
            return;
        }

        let minimum = signatures
            .iter()
            .map(|signature| {
                signature
                    .parameters
                    .iter()
                    .take_while(|parameter| !parameter.optional && !parameter.is_rest)
                    .count()
            })
            .min()
            .unwrap_or(0);
        let maximum = signatures
            .iter()
            .map(static_function_maximum_arity)
            .reduce(|left, right| match (left, right) {
                (Some(left), Some(right)) => Some(left.max(right)),
                _ => None,
            })
            .flatten();
        let expected = match maximum {
            Some(maximum) if maximum == minimum => format!("{minimum}"),
            Some(maximum) => format!("{minimum} to {maximum}"),
            None => format!("at least {minimum}"),
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            identifier.span,
            "argument-count",
            format!(
                "call to `{}` expects {expected} argument(s), but {argument_count} were provided",
                identifier.name
            ),
        ));
    }

    fn static_function_parameter_accepts_type(
        &self,
        signature: &StaticFunctionSignature,
        index: usize,
        actual: usize,
    ) -> Option<bool> {
        let parameter = signature.parameters.get(index).or_else(|| {
            signature
                .parameters
                .last()
                .filter(|parameter| parameter.is_rest)
        })?;
        if parameter.optional && matches!(self.types.get(actual), Some(StaticType::Undefined)) {
            return Some(true);
        }
        let expected = if parameter.is_rest {
            match self.types.get(parameter.type_id) {
                Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => *element,
                _ => parameter.type_id,
            }
        } else {
            parameter.type_id
        };
        Some(self.static_types_compatible(expected, actual))
    }

    fn check_namespace_value_call(
        &mut self,
        callee: &Expression,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        is_new: bool,
    ) {
        let Some(type_id) = self.namespace_member_expression_type(callee) else {
            return;
        };
        let Some(StaticType::Function { signatures }) = self.types.get(type_id).cloned() else {
            return;
        };
        let signatures = signatures
            .into_iter()
            .filter(|signature| signature.is_construct == is_new)
            .collect::<Vec<_>>();
        if signatures.is_empty() {
            return;
        }
        if self.has_non_exact_spread(arguments) {
            self.check_static_sequence_spread_against_rest(
                &self.display_static_type(type_id),
                &signatures,
                arguments,
            );
            return;
        }
        let argument_count = self
            .expanded_argument_types(arguments)
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure.is_some());
        let mut count_matched = false;
        let mut accepted = false;
        let mut unknown = false;
        for signature in &signatures {
            let minimum = signature
                .parameters
                .iter()
                .take_while(|parameter| !parameter.optional && !parameter.is_rest)
                .count();
            let maximum = static_function_maximum_arity(signature);
            if argument_count < minimum || maximum.is_some_and(|maximum| argument_count > maximum) {
                continue;
            }
            count_matched = true;
            if self
                .static_signature_call_compatibility(
                    signature,
                    arguments,
                    usize::from(trailing_closure.is_some()),
                )
                .is_some()
            {
                accepted = true;
            } else if arguments.iter().any(|argument| match argument {
                CallArgument::Expression(expression) => {
                    self.static_type_for_expression(expression).is_none()
                }
                CallArgument::Spread(_) => false,
            }) {
                unknown = true;
            }
        }
        if accepted || unknown {
            return;
        }
        if count_matched {
            self.diagnostics.push(Diagnostic::error_with_code(
                callee.span,
                "argument-type",
                "arguments do not match the namespace member signature",
            ));
            return;
        }
        let minimum = signatures
            .iter()
            .map(|signature| {
                signature
                    .parameters
                    .iter()
                    .take_while(|parameter| !parameter.optional && !parameter.is_rest)
                    .count()
            })
            .min()
            .unwrap_or(0);
        let maximum = signatures
            .iter()
            .map(static_function_maximum_arity)
            .reduce(|left, right| match (left, right) {
                (Some(left), Some(right)) => Some(left.max(right)),
                _ => None,
            })
            .flatten();
        let expected = match maximum {
            Some(maximum) if maximum == minimum => format!("{minimum}"),
            Some(maximum) => format!("{minimum} to {maximum}"),
            None => format!("at least {minimum}"),
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            callee.span,
            "argument-count",
            format!(
                "namespace member call expects {expected} argument(s), but {argument_count} were provided"
            ),
        ));
    }

    fn check_interface_call_contracts(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        is_new: bool,
    ) {
        let Some(type_id) = self.static_type_for_expression(callee) else {
            return;
        };
        let Some(static_type) = self.types.get(type_id).cloned() else {
            return;
        };
        let Some((contract, base_substitutions)) = self.interface_contract_instance(&static_type)
        else {
            return;
        };
        let contracts = if is_new || !contract.construct_signatures.is_empty() {
            &contract.construct_signatures
        } else {
            &contract.call_signatures
        };
        if contracts.is_empty() {
            return;
        }

        let label = direct_identifier(callee)
            .map(|identifier| identifier.name.clone())
            .unwrap_or_else(|| match &static_type {
                StaticType::Interface(name)
                | StaticType::GenericInterface { name, .. }
                | StaticType::Class(name)
                | StaticType::GenericClass { name, .. } => name.clone(),
                _ => self.display_static_type(type_id),
            });
        if self.has_non_exact_spread(arguments) {
            self.check_callable_sequence_spread_against_rest(
                &label,
                contracts,
                type_arguments,
                arguments,
                &base_substitutions,
            );
            return;
        }
        let argument_count = self
            .expanded_argument_types(arguments)
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure.is_some());
        let mut count_matched = false;
        let mut arity_matched = type_arguments.is_empty();
        let mut candidates = 0usize;
        let mut first_failure = None;
        for signature in contracts {
            if !Self::callable_accepts_argument_count(signature, argument_count) {
                continue;
            }
            count_matched = true;
            if !type_arguments.is_empty() {
                if !type_parameter_arity(&signature.type_parameters).accepts(type_arguments.len()) {
                    continue;
                }
                arity_matched = true;
            }
            match self.call_substitutions(signature, type_arguments, arguments, &base_substitutions)
            {
                Ok(_) => candidates += 1,
                Err(failure) => {
                    if first_failure.is_none() {
                        first_failure = Some(failure);
                    }
                }
            }
        }
        if candidates != 0 {
            return;
        }
        if !count_matched {
            let minimum = contracts
                .iter()
                .map(required_callable_parameter_count)
                .min()
                .unwrap_or(0);
            let maximum = contracts
                .iter()
                .map(maximum_callable_parameter_count)
                .reduce(|left, right| match (left, right) {
                    (Some(left), Some(right)) => Some(left.max(right)),
                    _ => None,
                })
                .flatten();
            let expected = match maximum {
                Some(maximum) if maximum == minimum => format!("{minimum}"),
                Some(maximum) => format!("{minimum} to {maximum}"),
                None => format!("at least {minimum}"),
            };
            self.diagnostics.push(Diagnostic::error_with_code(
                callee.span,
                "argument-count",
                format!(
                    "call to `{label}` expects {expected} argument(s), but {argument_count} were provided"
                ),
            ));
            return;
        }
        if !arity_matched {
            self.diagnostics.push(Diagnostic::error_with_code(
                callee.span,
                "type-argument-count",
                format!(
                    "no call signature of `{label}` accepts {} explicit type argument(s)",
                    type_arguments.len()
                ),
            ));
            return;
        }
        if let Some(failure) = first_failure {
            self.report_call_inference_failure(callee.span, &label, failure);
        } else {
            self.diagnostics.push(Diagnostic::error_with_code(
                callee.span,
                "argument-type",
                format!("arguments do not match any call signature of `{label}`"),
            ));
        }
    }

    fn check_method_call_contracts(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
    ) {
        if direct_identifier(callee).is_some() {
            return;
        }
        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return;
        };
        let Some(receiver) = self.known_receiver(object) else {
            return;
        };
        let class_parameter_count = self
            .classes
            .get(&receiver.class_name)
            .map(|info| info.type_parameters.len())
            .unwrap_or(0);
        if class_parameter_count != 0 && receiver.class_arguments.len() != class_parameter_count {
            return;
        }
        let Some(contracts) = self.method_contracts(
            &receiver.class_name,
            &property.name,
            receiver.is_static,
            &mut HashSet::new(),
        ) else {
            return;
        };
        if contracts.is_empty() {
            return;
        }

        let method_label = format!("{}.{}", receiver.class_name, property.name);
        let base_substitutions =
            self.class_type_substitutions(&receiver.class_name, &receiver.class_arguments);
        if self.has_non_exact_spread(arguments) {
            self.check_callable_sequence_spread_against_rest(
                &method_label,
                &contracts,
                type_arguments,
                arguments,
                &base_substitutions,
            );
            return;
        }
        let argument_count = self
            .expanded_argument_types(arguments)
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure.is_some());
        let mut count_matched = false;
        let mut type_arity_matched = type_arguments.is_empty();
        let mut explicit_type_arguments_valid = type_arguments.is_empty();
        let mut first_constraint_failure = None;
        let mut first_inference_failure = None;
        let mut candidates = Vec::new();

        for (index, contract) in contracts.iter().enumerate() {
            if !Self::callable_accepts_argument_count(contract, argument_count) {
                continue;
            }
            count_matched = true;
            if !type_arguments.is_empty() {
                let arity = type_parameter_arity(&contract.type_parameters);
                if !arity.accepts(type_arguments.len()) {
                    continue;
                }
            }
            type_arity_matched = true;
            if !type_arguments.is_empty() {
                if let Some(failure) = self.contract_type_argument_constraint_failure(
                    contract,
                    type_arguments,
                    &base_substitutions,
                ) {
                    if first_constraint_failure.is_none() {
                        first_constraint_failure = Some(failure);
                    }
                    continue;
                }
            }
            explicit_type_arguments_valid = true;
            let substitutions = match self.call_substitutions(
                contract,
                type_arguments,
                arguments,
                &base_substitutions,
            ) {
                Ok(substitutions) => substitutions,
                Err(error) => {
                    if first_inference_failure.is_none() {
                        first_inference_failure = Some(error);
                    }
                    continue;
                }
            };
            candidates.push((index, substitutions));
        }

        if !count_matched {
            let minimum = contracts
                .iter()
                .map(required_callable_parameter_count)
                .min()
                .unwrap_or(0);
            let maximum = contracts
                .iter()
                .map(maximum_callable_parameter_count)
                .reduce(|left, right| match (left, right) {
                    (Some(left), Some(right)) => Some(left.max(right)),
                    _ => None,
                })
                .flatten();
            let expected = match maximum {
                Some(maximum) if maximum == minimum => format!("{minimum}"),
                Some(maximum) => format!("{minimum} to {maximum}"),
                None => format!("at least {minimum}"),
            };
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "argument-count",
                format!(
                    "call to `{method_label}` expects {expected} argument(s), but {argument_count} were provided"
                ),
            ));
            return;
        }

        if candidates.is_empty() {
            if !type_arity_matched {
                self.diagnostics.push(Diagnostic::error_with_code(
                    property.span,
                    "type-argument-count",
                    format!(
                        "no overload of `{method_label}` accepts {} explicit type argument(s)",
                        type_arguments.len()
                    ),
                ));
            } else if !explicit_type_arguments_valid {
                if let Some((span, actual, constraint, parameter)) = first_constraint_failure {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "type-argument-constraint",
                        format!(
                            "type argument `{}` does not satisfy constraint `{}` for type parameter `{parameter}` of `{method_label}`",
                            self.display_static_type(actual),
                            self.display_static_type(constraint)
                        ),
                    ));
                }
            } else if let Some(failure) = first_inference_failure {
                match failure {
                    CallInferenceFailure::Conflict {
                        parameter,
                        first,
                        second,
                    } => {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            property.span,
                            "generic-inference",
                            format!(
                                "cannot infer a unique type for `{parameter}` in call to `{method_label}`: `{}` and `{}` both constrain it",
                                self.display_static_type(first),
                                self.display_static_type(second)
                            ),
                        ));
                    }
                    CallInferenceFailure::Constraint {
                        parameter,
                        argument,
                        constraint,
                    } => {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            property.span,
                            "type-argument-constraint",
                            format!(
                                "inferred type `{}` does not satisfy constraint `{}` for type parameter `{parameter}` of `{method_label}`",
                                self.display_static_type(argument),
                                self.display_static_type(constraint)
                            ),
                        ));
                    }
                    CallInferenceFailure::Unresolved { parameter } => {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            property.span,
                            "generic-inference",
                            format!(
                                "cannot infer type parameter `{parameter}` for call to `{method_label}`; provide explicit type arguments"
                            ),
                        ));
                    }
                    CallInferenceFailure::Argument { .. } => {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            property.span,
                            "argument-type",
                            format!("arguments do not match any overload of `{method_label}`"),
                        ));
                    }
                }
            } else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    property.span,
                    "argument-type",
                    format!("arguments do not match any overload of `{method_label}`"),
                ));
            }
            return;
        }

        let best = candidates
            .iter()
            .filter(|(candidate_index, candidate_substitutions)| {
                !candidates.iter().any(|(other_index, other_substitutions)| {
                    other_index != candidate_index
                        && self.contract_more_specific(
                            &contracts[*other_index],
                            other_substitutions,
                            &contracts[*candidate_index],
                            candidate_substitutions,
                        )
                })
            })
            .collect::<Vec<_>>();
        if best.len() != 1 {
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "ambiguous-overload",
                format!(
                    "call to `{method_label}` is ambiguous between multiple equally specific overloads"
                ),
            ));
        }
    }

    fn check_promise_method_call(
        &mut self,
        callee: &Expression,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
    ) {
        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return;
        };
        let Some((value, error)) = self.promise_receiver(object) else {
            return;
        };
        let method = property.name.as_str();
        let argument_count = arguments.len() + usize::from(trailing_closure.is_some());
        let expected = match method {
            "then" => (0, 2),
            "catch" => (1, 1),
            "finally" => (0, 1),
            _ => return,
        };
        if argument_count < expected.0 || argument_count > expected.1 {
            let expected_text = if expected.0 == expected.1 {
                expected.0.to_string()
            } else {
                format!("{} to {}", expected.0, expected.1)
            };
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "argument-count",
                format!(
                    "call to `Promise.{method}` expects {expected_text} argument(s), but {argument_count} were provided"
                ),
            ));
            return;
        }

        let callbacks = match method {
            "then" => vec![(0, Some(value)), (1, Some(error))],
            "catch" => vec![(0, Some(error))],
            "finally" => vec![(0, None)],
            _ => Vec::new(),
        };
        for (index, expected_parameter) in callbacks {
            if self.promise_callback_is_absent(arguments, trailing_closure, index) {
                continue;
            }
            let span = if let Some(CallArgument::Expression(expression)) = arguments.get(index) {
                expression.span
            } else if index == arguments.len() {
                trailing_closure.map_or(property.span, |closure| closure.span)
            } else {
                property.span
            };
            let Some(callback_type) =
                self.promise_callback_static_type(arguments, trailing_closure, index)
            else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "argument-type",
                    format!("callback {index} of `Promise.{method}` must be a function"),
                ));
                continue;
            };
            let Some(StaticType::Function { signatures }) = self.types.get(callback_type).cloned()
            else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "argument-type",
                    format!("callback {index} of `Promise.{method}` must be a function"),
                ));
                continue;
            };
            let compatible = signatures.iter().any(|signature| {
                if let Some(expected_parameter) = expected_parameter {
                    signature.parameters.first().is_none_or(|parameter| {
                        self.static_types_compatible(parameter.type_id, expected_parameter)
                    })
                } else {
                    signature
                        .parameters
                        .iter()
                        .take_while(|parameter| !parameter.optional && !parameter.is_rest)
                        .count()
                        == 0
                }
            });
            if compatible {
                continue;
            }
            let detail = expected_parameter.map_or_else(
                || "must not require parameters".to_owned(),
                |expected_parameter| {
                    format!(
                        "must accept `{}`",
                        self.display_static_type(expected_parameter)
                    )
                },
            );
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "argument-type",
                format!("callback {index} of `Promise.{method}` {detail}"),
            ));
        }
    }

    fn check_promise_static_call(&mut self, callee: &Expression, arguments: &[CallArgument]) {
        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return;
        };
        if !self.is_promise_static_expression(object) {
            return;
        }
        if arguments
            .iter()
            .any(|argument| matches!(argument, CallArgument::Spread(_)))
        {
            return;
        }
        let method = property.name.as_str();
        let (minimum, maximum) = match method {
            "resolve" => (0, 1),
            "reject" | "all" | "allSettled" | "any" | "race" => (1, 1),
            _ => return,
        };
        let argument_count = arguments.len();
        if argument_count < minimum || argument_count > maximum {
            let expected = if minimum == maximum {
                minimum.to_string()
            } else {
                format!("{minimum} to {maximum}")
            };
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "argument-count",
                format!(
                    "call to `Promise.{method}` expects {expected} argument(s), but {argument_count} were provided"
                ),
            ));
            return;
        }
        if method == "reject" {
            let Some(CallArgument::Expression(expression)) = arguments.first() else {
                return;
            };
            let Some(type_id) = self.static_type_for_expression(expression) else {
                return;
            };
            let error_type = self
                .static_type_for_annotation(&TypeNode {
                    span: expression.span,
                    kind: TypeNodeKind::Named {
                        name: Identifier {
                            span: expression.span,
                            name: "Error".to_owned(),
                        },
                        arguments: Vec::new(),
                    },
                })
                .unwrap_or_else(|| self.intern_type(StaticType::Class("Error".to_owned())));
            if !self.static_types_compatible(error_type, type_id) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    expression.span,
                    "argument-type",
                    format!(
                        "argument 1 of `Promise.reject` must extend `Error`, but received `{}`",
                        self.display_static_type(type_id)
                    ),
                ));
            }
            return;
        }
        if !matches!(method, "all" | "allSettled" | "any" | "race") {
            return;
        }
        let Some(CallArgument::Expression(expression)) = arguments.first() else {
            return;
        };
        let Some(type_id) = self.static_type_for_expression(expression) else {
            return;
        };
        if matches!(
            self.types.get(type_id),
            Some(
                StaticType::Array(_)
                    | StaticType::ReadonlyArray(_)
                    | StaticType::Tuple(_)
                    | StaticType::ReadonlyTuple(_)
            )
        ) {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            expression.span,
            "argument-type",
            format!(
                "argument 1 of `Promise.{method}` expects an array of promises, but received `{}`",
                self.display_static_type(type_id)
            ),
        ));
    }

    fn contract_type_argument_constraint_failure(
        &mut self,
        contract: &CallableContract,
        type_arguments: &[TypeNode],
        base_substitutions: &HashMap<String, usize>,
    ) -> Option<(Span, usize, usize, String)> {
        let mut substitutions = base_substitutions.clone();
        for (parameter, argument) in contract.type_parameters.iter().zip(type_arguments) {
            if let Some(argument_type) =
                self.static_type_for_annotation_inner(argument, &substitutions, &mut HashSet::new())
            {
                substitutions.insert(parameter.name.name.clone(), argument_type);
            }
        }
        for (parameter, argument) in contract.type_parameters.iter().zip(type_arguments) {
            let Some(constraint) = &parameter.constraint else {
                continue;
            };
            let Some(constraint_type) = self.static_type_for_annotation_inner(
                constraint,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            let Some(argument_type) = self.static_type_for_annotation_inner(
                argument,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            if self.static_types_compatible(constraint_type, argument_type) {
                continue;
            }
            return Some((
                argument.span,
                argument_type,
                constraint_type,
                parameter.name.name.clone(),
            ));
        }
        None
    }

    fn signature_compatibility(
        &mut self,
        signature: &FunctionSignature,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
    ) -> SignatureCompatibility {
        let mut unknown = false;
        if arguments
            .iter()
            .any(|argument| matches!(argument, CallArgument::Spread(_)))
        {
            let Some(expanded) = self.expanded_argument_types(arguments) else {
                return SignatureCompatibility::Unknown;
            };
            for (index, actual) in expanded.iter().copied().enumerate() {
                let Some(parameter) = signature.parameters.get(index).or_else(|| {
                    signature
                        .parameters
                        .last()
                        .filter(|parameter| parameter.is_rest)
                }) else {
                    return SignatureCompatibility::Mismatch(index);
                };
                match self.signature_parameter_accepts_static_type(parameter, actual) {
                    Some(true) => {}
                    Some(false) => return SignatureCompatibility::Mismatch(index),
                    None => unknown = true,
                }
            }
            if let Some(arrow) = trailing_closure {
                let index = expanded.len();
                let Some(parameter) = signature.parameters.get(index).or_else(|| {
                    signature
                        .parameters
                        .last()
                        .filter(|parameter| parameter.is_rest)
                }) else {
                    return SignatureCompatibility::Mismatch(index);
                };
                let Some(function_type) = parameter
                    .type_node
                    .as_ref()
                    .and_then(function_type_signature)
                else {
                    return SignatureCompatibility::Unknown;
                };
                match self.arrow_signature_compatibility(arrow, function_type) {
                    Some(true) => {}
                    Some(false) => return SignatureCompatibility::Mismatch(index),
                    None => unknown = true,
                }
            }
            return if unknown {
                SignatureCompatibility::Unknown
            } else {
                SignatureCompatibility::Accepted
            };
        }
        for (index, argument) in arguments.iter().enumerate() {
            let CallArgument::Expression(expression) = argument else {
                return SignatureCompatibility::Unknown;
            };
            let Some(parameter) = signature.parameters.get(index) else {
                if signature
                    .parameters
                    .last()
                    .is_some_and(|parameter| parameter.is_rest)
                {
                    unknown = true;
                    continue;
                }
                return SignatureCompatibility::Mismatch(index);
            };
            if parameter.is_rest {
                unknown = true;
                continue;
            }
            if let ExpressionKind::Arrow(arrow) = &expression.kind {
                let Some(function_type) = parameter
                    .type_node
                    .as_ref()
                    .and_then(function_type_signature)
                else {
                    unknown = true;
                    continue;
                };
                match self.arrow_signature_compatibility(arrow, function_type) {
                    Some(true) => {}
                    Some(false) => return SignatureCompatibility::Mismatch(index),
                    None => unknown = true,
                }
                continue;
            }
            let Some(static_type) = self.static_type_for_expression(expression) else {
                unknown = true;
                continue;
            };
            if parameter.optional
                && matches!(self.types.get(static_type), Some(StaticType::Undefined))
            {
                continue;
            }
            let compatibility = if let Some(type_node) = &parameter.type_node {
                self.static_type_for_annotation(type_node).map(|expected| {
                    self.static_types_compatible(expected, static_type)
                        || self.static_array_literal_accepts_type(expected, expression)
                })
            } else {
                self.parameter_accepts_static_type(
                    &parameter.type_kind,
                    self.types
                        .get(static_type)
                        .expect("interned static type must exist"),
                )
            };
            match compatibility {
                Some(true) => {}
                Some(false) => return SignatureCompatibility::Mismatch(index),
                None => unknown = true,
            }
        }
        if let Some(arrow) = trailing_closure {
            let index = arguments.len();
            let Some(parameter) = signature.parameters.get(index) else {
                return SignatureCompatibility::Mismatch(index);
            };
            if parameter.is_rest {
                return SignatureCompatibility::Unknown;
            }
            let Some(function_type) = parameter
                .type_node
                .as_ref()
                .and_then(function_type_signature)
            else {
                return SignatureCompatibility::Unknown;
            };
            match self.arrow_signature_compatibility(arrow, function_type) {
                Some(true) => {}
                Some(false) => return SignatureCompatibility::Mismatch(index),
                None => unknown = true,
            }
        }
        if unknown {
            SignatureCompatibility::Unknown
        } else {
            SignatureCompatibility::Accepted
        }
    }

    fn signature_more_specific_for_arguments(
        &mut self,
        candidate: &FunctionSignature,
        other: &FunctionSignature,
    ) -> bool {
        let structurally_more_specific = signature_more_specific(candidate, other);
        let candidate_types = candidate
            .parameters
            .iter()
            .filter_map(|parameter| parameter.type_node.as_ref())
            .map(|type_node| self.static_type_for_annotation(type_node))
            .collect::<Option<Vec<_>>>();
        let other_types = other
            .parameters
            .iter()
            .filter_map(|parameter| parameter.type_node.as_ref())
            .map(|type_node| self.static_type_for_annotation(type_node))
            .collect::<Option<Vec<_>>>();
        let (Some(candidate_types), Some(other_types)) = (candidate_types, other_types) else {
            return false;
        };
        if candidate_types.len() != other_types.len() || candidate_types.is_empty() {
            return false;
        }
        let mut candidate_accepts_other = true;
        let mut other_accepts_candidate = true;
        for (candidate, other) in candidate_types.iter().zip(&other_types) {
            candidate_accepts_other &= self.static_types_compatible(*candidate, *other);
            other_accepts_candidate &= self.static_types_compatible(*other, *candidate);
        }
        if candidate_accepts_other != other_accepts_candidate {
            return candidate_accepts_other;
        }
        structurally_more_specific
    }

    fn signature_parameter_accepts_static_type(
        &mut self,
        parameter: &ParameterSignature,
        actual: usize,
    ) -> Option<bool> {
        if parameter.optional && matches!(self.types.get(actual), Some(StaticType::Undefined)) {
            return Some(true);
        }
        if parameter.is_rest {
            if let Some(type_node) = &parameter.type_node {
                let type_node = rest_element_type_node(type_node).unwrap_or(type_node);
                if let Some(expected) = self.static_type_for_annotation(type_node) {
                    return Some(self.static_types_compatible(expected, actual));
                }
            }
            let parameter = match &parameter.type_kind {
                ParameterTypeKind::Array(element) | ParameterTypeKind::ReadonlyArray(element) => {
                    element.as_ref()
                }
                parameter => parameter,
            };
            return self.parameter_accepts_static_type(parameter, self.types.get(actual)?);
        }
        if let Some(type_node) = &parameter.type_node {
            let expected = self.static_type_for_annotation(type_node)?;
            return Some(self.static_types_compatible(expected, actual));
        }
        self.parameter_accepts_static_type(&parameter.type_kind, self.types.get(actual)?)
    }

    fn arrow_signature_compatibility(
        &mut self,
        arrow: &ArrowFunctionExpression,
        function_type: &TypeFunction,
    ) -> Option<bool> {
        if function_type.is_construct {
            return Some(false);
        }
        let expected_node = TypeNode {
            span: arrow.span,
            kind: TypeNodeKind::Function(function_type.clone()),
        };
        let expected = self.static_type_for_annotation(&expected_node)?;
        let actual = self
            .expression_static_types
            .get(&(arrow.span.start, arrow.span.end))
            .copied()
            .or_else(|| self.arrow_function_static_type(arrow, None))?;
        Some(self.static_types_compatible(expected, actual))
    }

    fn parameter_accepts_static_type(
        &self,
        parameter: &ParameterTypeKind,
        argument: &StaticType,
    ) -> Option<bool> {
        match parameter {
            ParameterTypeKind::Any => None,
            ParameterTypeKind::Number => Some(matches!(
                argument,
                StaticType::Number | StaticType::Literal(StaticLiteral::Number(_))
            )),
            ParameterTypeKind::String => Some(matches!(
                argument,
                StaticType::String | StaticType::Literal(StaticLiteral::String(_))
            )),
            ParameterTypeKind::Boolean => Some(matches!(
                argument,
                StaticType::Boolean | StaticType::Literal(StaticLiteral::Boolean(_))
            )),
            ParameterTypeKind::BigInt => Some(matches!(
                argument,
                StaticType::BigInt | StaticType::Literal(StaticLiteral::BigInt(_))
            )),
            ParameterTypeKind::Symbol => Some(matches!(argument, StaticType::Symbol)),
            ParameterTypeKind::Array(element) => {
                let StaticType::Array(actual) = argument else {
                    return Some(false);
                };
                self.parameter_accepts_static_type(
                    element,
                    self.types.get(*actual).expect("interned array element"),
                )
            }
            ParameterTypeKind::ReadonlyArray(element) => {
                let (StaticType::Array(actual) | StaticType::ReadonlyArray(actual)) = argument
                else {
                    return Some(false);
                };
                self.parameter_accepts_static_type(
                    element,
                    self.types.get(*actual).expect("interned array element"),
                )
            }
            ParameterTypeKind::Intersection(members) => {
                let mut unknown = false;
                for member in members {
                    match self.parameter_accepts_static_type(member, argument) {
                        Some(true) => {}
                        Some(false) => return Some(false),
                        None => unknown = true,
                    }
                }
                if unknown {
                    None
                } else {
                    Some(true)
                }
            }
            ParameterTypeKind::Promise { value, error } => {
                let StaticType::Promise {
                    value: actual_value,
                    error: actual_error,
                } = argument
                else {
                    return Some(false);
                };
                let value_match = self.parameter_accepts_static_type(
                    value,
                    self.types
                        .get(*actual_value)
                        .expect("interned promise value"),
                )?;
                let error_match = self.parameter_accepts_static_type(
                    error,
                    self.types
                        .get(*actual_error)
                        .expect("interned promise error"),
                )?;
                Some(value_match && error_match)
            }
            ParameterTypeKind::Tuple(elements) => {
                let (StaticType::Tuple(actual) | StaticType::ReadonlyTuple(actual)) = argument
                else {
                    return Some(false);
                };
                if elements.len() != actual.len() {
                    return Some(false);
                }
                let mut unknown = false;
                for (expected, actual) in elements.iter().zip(actual) {
                    match self.parameter_accepts_static_type(
                        expected,
                        self.types.get(*actual).expect("interned tuple element"),
                    ) {
                        Some(true) => {}
                        Some(false) => return Some(false),
                        None => unknown = true,
                    }
                }
                if unknown {
                    None
                } else {
                    Some(true)
                }
            }
            ParameterTypeKind::Named(name) if name == "null" => {
                Some(matches!(argument, StaticType::Null))
            }
            ParameterTypeKind::Named(name) if name == "undefined" => {
                Some(matches!(argument, StaticType::Undefined))
            }
            ParameterTypeKind::Named(name) if self.enums.contains_key(name) => Some(matches!(
                argument,
                StaticType::Enum(actual) | StaticType::GenericEnum { name: actual, .. }
                    if actual == name
            )),
            ParameterTypeKind::Named(name) if self.interfaces.contains_key(name) => {
                Some(match argument {
                    StaticType::Interface(actual) => actual == name,
                    StaticType::Class(actual) => self.class_implements(actual, name),
                    StaticType::GenericClass { name: actual, .. } => {
                        self.class_implements(actual, name)
                    }
                    StaticType::Null | StaticType::Undefined => false,
                    _ => false,
                })
            }
            ParameterTypeKind::Named(name) if self.classes.contains_key(name) => {
                Some(match argument {
                    StaticType::Class(actual) => self.class_derives_from(actual, name),
                    StaticType::GenericClass { name: actual, .. } => {
                        self.class_derives_from(actual, name)
                    }
                    StaticType::Null | StaticType::Undefined => false,
                    _ => false,
                })
            }
            ParameterTypeKind::Named(_) => None,
        }
    }

    fn static_types_compatible(&self, expected_id: usize, actual_id: usize) -> bool {
        let (Some(expected), Some(actual)) =
            (self.types.get(expected_id), self.types.get(actual_id))
        else {
            return true;
        };
        if let (
            StaticType::GenericClass {
                name: expected_name,
                arguments: expected_arguments,
            },
            StaticType::GenericClass {
                name: actual_name,
                arguments: actual_arguments,
            },
        ) = (expected, actual)
        {
            if expected_name == actual_name
                && stdlib::export_by_name(expected_name)
                    .is_some_and(|export| export.name == "SuppressedError")
            {
                return true;
            }
            if expected_name == actual_name
                && expected_arguments.len() == actual_arguments.len()
                && expected_arguments
                    .iter()
                    .any(|argument| matches!(self.types.get(*argument), Some(StaticType::Unknown)))
            {
                return expected_arguments.iter().zip(actual_arguments).all(
                    |(expected, actual)| {
                        matches!(self.types.get(*expected), Some(StaticType::Unknown))
                            || (self.static_types_compatible(*expected, *actual)
                                && self.static_types_compatible(*actual, *expected))
                    },
                );
            }
        }
        match (expected, actual) {
            (StaticType::Union(expected_members), StaticType::Union(actual_members)) => {
                actual_members.iter().all(|actual| {
                    expected_members
                        .iter()
                        .any(|expected| self.static_types_compatible(*expected, *actual))
                })
            }
            (StaticType::Union(expected_members), _) => expected_members
                .iter()
                .any(|expected| self.static_types_compatible(*expected, actual_id)),
            (_, StaticType::Union(actual_members)) => actual_members
                .iter()
                .all(|actual| self.static_types_compatible(expected_id, *actual)),
            (StaticType::Intersection(expected_members), _) => expected_members
                .iter()
                .all(|expected| self.static_types_compatible(*expected, actual_id)),
            (_, StaticType::Intersection(actual_members)) => actual_members
                .iter()
                .any(|actual| self.static_types_compatible(expected_id, *actual)),
            (StaticType::Unknown, _) => true,
            (_, StaticType::Unknown) => false,
            (_, StaticType::Never) => true,
            (StaticType::Never, _) => false,
            (StaticType::Void, StaticType::Void | StaticType::Undefined) => true,
            (StaticType::Null, StaticType::Null)
            | (StaticType::Undefined, StaticType::Undefined)
            | (StaticType::Number, StaticType::Number)
            | (StaticType::String, StaticType::String)
            | (StaticType::Boolean, StaticType::Boolean)
            | (StaticType::BigInt, StaticType::BigInt)
            | (StaticType::Symbol, StaticType::Symbol)
            | (StaticType::Object, StaticType::Object) => true,
            (StaticType::Literal(expected), StaticType::Literal(actual)) => expected == actual,
            (StaticType::Number, StaticType::Literal(StaticLiteral::Number(_)))
            | (StaticType::String, StaticType::Literal(StaticLiteral::String(_)))
            | (StaticType::Boolean, StaticType::Literal(StaticLiteral::Boolean(_)))
            | (StaticType::BigInt, StaticType::Literal(StaticLiteral::BigInt(_))) => true,
            (StaticType::Object, _) if is_reference_type(actual) => true,
            (
                StaticType::Function {
                    signatures: expected_signatures,
                },
                StaticType::Function {
                    signatures: actual_signatures,
                },
            ) => expected_signatures.iter().all(|expected| {
                actual_signatures
                    .iter()
                    .any(|actual| self.static_function_signature_assignable(expected, actual))
            }),
            (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::Function { signatures },
            ) => self.interface_accepts_function_signatures(expected_id, signatures),
            (StaticType::Tuple(expected), StaticType::Tuple(actual)) => {
                expected.len() == actual.len()
                    && expected.iter().zip(actual).all(|(expected, actual)| {
                        self.static_types_compatible(*expected, *actual)
                            && self.static_types_compatible(*actual, *expected)
                    })
            }
            (
                StaticType::ReadonlyTuple(expected),
                StaticType::Tuple(actual) | StaticType::ReadonlyTuple(actual),
            ) => {
                expected.len() == actual.len()
                    && expected
                        .iter()
                        .zip(actual)
                        .all(|(expected, actual)| self.static_types_compatible(*expected, *actual))
            }
            (StaticType::Array(expected), StaticType::Array(actual)) => {
                matches!(self.types.get(*actual), Some(StaticType::Never))
                    || (self.static_types_compatible(*expected, *actual)
                        && self.static_types_compatible(*actual, *expected))
            }
            (StaticType::ReadonlyArray(expected), StaticType::ReadonlyArray(actual))
            | (StaticType::ReadonlyArray(expected), StaticType::Array(actual)) => {
                self.static_types_compatible(*expected, *actual)
            }
            (
                StaticType::Promise {
                    value: expected_value,
                    error: expected_error,
                },
                StaticType::Promise {
                    value: actual_value,
                    error: actual_error,
                },
            ) => {
                self.static_types_compatible(*expected_value, *actual_value)
                    && self.static_types_compatible(*expected_error, *actual_error)
            }
            (StaticType::Enum(expected), StaticType::Enum(actual)) => expected == actual,
            (
                StaticType::GenericEnum {
                    name: expected,
                    arguments: expected_arguments,
                },
                StaticType::GenericEnum {
                    name: actual,
                    arguments: actual_arguments,
                },
            ) => {
                expected == actual
                    && expected_arguments.len() == actual_arguments.len()
                    && expected_arguments
                        .iter()
                        .zip(actual_arguments)
                        .all(|(expected, actual)| {
                            self.static_types_compatible(*expected, *actual)
                                && self.static_types_compatible(*actual, *expected)
                        })
            }
            (StaticType::Enum(expected), StaticType::GenericEnum { name: actual, .. }) => {
                expected == actual
            }
            (StaticType::GenericEnum { name: expected, .. }, StaticType::Enum(actual)) => {
                expected == actual
            }
            (StaticType::Class(_) | StaticType::GenericClass { .. }, StaticType::Class(actual))
            | (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::Class(actual),
            ) => {
                self.named_type_satisfies_static_type(actual, &[], expected_id, &mut HashSet::new())
            }
            (
                StaticType::Class(_) | StaticType::GenericClass { .. },
                StaticType::GenericClass {
                    name: actual,
                    arguments,
                },
            )
            | (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::GenericClass {
                    name: actual,
                    arguments,
                },
            ) => {
                let argument_shapes = arguments
                    .iter()
                    .map(|argument| self.static_type_shape_key(*argument))
                    .collect::<Vec<_>>();
                self.named_type_satisfies_static_type(
                    actual,
                    &argument_shapes,
                    expected_id,
                    &mut HashSet::new(),
                )
            }
            (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::Interface(actual),
            ) => {
                self.named_type_satisfies_static_type(actual, &[], expected_id, &mut HashSet::new())
            }
            (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::GenericInterface {
                    name: actual,
                    arguments,
                },
            ) => {
                if let StaticType::GenericInterface {
                    name: expected,
                    arguments: expected_arguments,
                } = expected
                {
                    if expected == actual && expected_arguments.len() == arguments.len() {
                        return self.generic_arguments_compatible_by_variance(
                            actual,
                            expected_arguments,
                            arguments,
                        );
                    }
                }
                let argument_shapes = arguments
                    .iter()
                    .map(|argument| self.static_type_shape_key(*argument))
                    .collect::<Vec<_>>();
                self.named_type_satisfies_static_type(
                    actual,
                    &argument_shapes,
                    expected_id,
                    &mut HashSet::new(),
                )
            }
            _ => false,
        }
    }

    fn generic_arguments_compatible_by_variance(
        &self,
        name: &str,
        expected_arguments: &[usize],
        actual_arguments: &[usize],
    ) -> bool {
        if expected_arguments == actual_arguments {
            return true;
        }
        let Some(contract) = self.interfaces.get(name) else {
            return false;
        };
        let parameters = contract
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.as_str())
            .collect::<Vec<_>>();
        for (index, (expected, actual)) in
            expected_arguments.iter().zip(actual_arguments).enumerate()
        {
            let Some(parameter) = parameters.get(index) else {
                return false;
            };
            let variance = self.interface_parameter_variance(name, parameter);
            let covariant = self.static_types_compatible(*expected, *actual);
            let contravariant = self.static_types_compatible(*actual, *expected);
            let compatible = match variance {
                TypeParameterVariance::Covariant => covariant,
                TypeParameterVariance::Contravariant => contravariant,
                TypeParameterVariance::Invariant | TypeParameterVariance::Absent => {
                    covariant && contravariant
                }
            };
            if !compatible {
                return false;
            }
        }
        true
    }

    fn interface_parameter_variance(&self, name: &str, parameter: &str) -> TypeParameterVariance {
        self.interface_parameter_variance_with_visited(name, parameter, &mut HashSet::new())
    }

    fn interface_parameter_variance_with_visited(
        &self,
        name: &str,
        parameter: &str,
        visited: &mut HashSet<(String, String)>,
    ) -> TypeParameterVariance {
        let Some(contract) = self.interfaces.get(name) else {
            return TypeParameterVariance::Invariant;
        };
        if !contract
            .type_parameters
            .iter()
            .any(|candidate| candidate.name.name == parameter)
        {
            return TypeParameterVariance::Absent;
        }
        let key = (name.to_owned(), parameter.to_owned());
        if !visited.insert(key.clone()) {
            // Coinductively assume a recursive occurrence preserves the
            // polarity of the surrounding position. Concrete writes or
            // inputs still mark the parameter invariant/contravariant.
            return TypeParameterVariance::Covariant;
        }
        let mut walk = VarianceWalk::default();
        for property in contract.properties.values() {
            let Some(type_node) = &property.type_node else {
                continue;
            };
            if property.readonly {
                self.walk_type_variance(
                    type_node,
                    parameter,
                    VariancePolarity::Covariant,
                    &mut walk,
                    visited,
                );
            } else {
                self.walk_invariant_type_variance(type_node, parameter, &mut walk, visited);
            }
        }
        for methods in contract
            .methods
            .values()
            .chain(contract.default_methods.values())
        {
            for method in methods {
                self.walk_callable_contract_variance(method, parameter, &mut walk, visited);
            }
        }
        for signature in contract
            .call_signatures
            .iter()
            .chain(&contract.construct_signatures)
        {
            self.walk_callable_contract_variance(signature, parameter, &mut walk, visited);
        }
        for base in &contract.base_types {
            self.walk_type_variance(
                base,
                parameter,
                VariancePolarity::Covariant,
                &mut walk,
                visited,
            );
        }
        visited.remove(&key);
        walk.finish()
    }

    fn walk_callable_contract_variance(
        &self,
        signature: &CallableContract,
        parameter: &str,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        if signature
            .type_parameters
            .iter()
            .any(|type_parameter| type_parameter.name.name == parameter)
        {
            return;
        }
        for parameter_contract in &signature.parameters {
            if let Some(type_node) = &parameter_contract.type_node {
                self.walk_type_variance(
                    type_node,
                    parameter,
                    VariancePolarity::Contravariant,
                    walk,
                    visited,
                );
            }
        }
        if let Some(return_type) = &signature.return_type {
            self.walk_type_variance(
                return_type,
                parameter,
                VariancePolarity::Covariant,
                walk,
                visited,
            );
        }
    }

    fn walk_type_function_variance(
        &self,
        function: &TypeFunction,
        parameter: &str,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        if function
            .type_parameters
            .iter()
            .any(|type_parameter| type_parameter.name.name == parameter)
        {
            return;
        }
        for parameter_type in &function.parameters {
            self.walk_type_variance(
                &parameter_type.type_node,
                parameter,
                VariancePolarity::Contravariant,
                walk,
                visited,
            );
        }
        self.walk_type_variance(
            &function.type_node,
            parameter,
            VariancePolarity::Covariant,
            walk,
            visited,
        );
    }

    fn walk_type_variance(
        &self,
        type_node: &TypeNode,
        parameter: &str,
        polarity: VariancePolarity,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if arguments.is_empty() {
                    if name.name == parameter {
                        walk.observe(polarity);
                    }
                    return;
                }
                self.walk_generic_arguments_variance(
                    &name.name, arguments, parameter, polarity, walk, visited,
                );
            }
            TypeNodeKind::Qualified { name, arguments } => {
                if arguments.is_empty() {
                    return;
                }
                let name = name
                    .segments
                    .iter()
                    .map(|segment| segment.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                self.walk_generic_arguments_variance(
                    &name, arguments, parameter, polarity, walk, visited,
                );
            }
            TypeNodeKind::Infer { name, constraint } => {
                if name.name != parameter {
                    if let Some(constraint) = constraint {
                        self.walk_invariant_type_variance(constraint, parameter, walk, visited);
                    }
                }
            }
            TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => {}
            TypeNodeKind::Array(element) => {
                self.walk_invariant_type_variance(element, parameter, walk, visited);
            }
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.walk_invariant_type_variance(object_type, parameter, walk, visited);
                self.walk_invariant_type_variance(index_type, parameter, walk, visited);
            }
            TypeNodeKind::Readonly(inner) => {
                self.walk_readonly_type_variance(inner, parameter, polarity, walk, visited);
            }
            TypeNodeKind::Tuple(elements) => {
                for element in elements {
                    self.walk_invariant_type_variance(element, parameter, walk, visited);
                }
            }
            TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => {
                self.walk_type_variance(inner, parameter, polarity, walk, visited);
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => {
                self.walk_type_variance(type_node, parameter, polarity, walk, visited);
            }
            TypeNodeKind::Function(function) => {
                self.walk_type_function_variance(function, parameter, walk, visited);
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                for nested in [check_type, extends_type, true_type, false_type] {
                    self.walk_invariant_type_variance(nested, parameter, walk, visited);
                }
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.walk_invariant_type_variance(left, parameter, walk, visited);
                self.walk_invariant_type_variance(right, parameter, walk, visited);
            }
            TypeNodeKind::Object(object) => {
                self.walk_type_object_variance(object, parameter, walk, visited);
            }
            TypeNodeKind::Mapped(mapped) => {
                self.walk_invariant_type_variance(&mapped.constraint, parameter, walk, visited);
                if let Some(name_type) = &mapped.name_type {
                    self.walk_invariant_type_variance(name_type, parameter, walk, visited);
                }
                self.walk_invariant_type_variance(&mapped.value_type, parameter, walk, visited);
            }
            TypeNodeKind::TemplateLiteral(template) => {
                for type_node in &template.types {
                    self.walk_invariant_type_variance(type_node, parameter, walk, visited);
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.walk_type_match_variance(match_expression, parameter, walk, visited);
            }
        }
    }

    fn walk_readonly_type_variance(
        &self,
        type_node: &TypeNode,
        parameter: &str,
        polarity: VariancePolarity,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        match &type_node.kind {
            TypeNodeKind::Array(element) => {
                self.walk_type_variance(element, parameter, polarity, walk, visited);
            }
            TypeNodeKind::Tuple(elements) => {
                for element in elements {
                    self.walk_type_variance(element, parameter, polarity, walk, visited);
                }
            }
            TypeNodeKind::Parenthesized(inner) => {
                self.walk_readonly_type_variance(inner, parameter, polarity, walk, visited);
            }
            _ => {
                self.walk_type_variance(type_node, parameter, polarity, walk, visited);
            }
        }
    }

    fn walk_invariant_type_variance(
        &self,
        type_node: &TypeNode,
        parameter: &str,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        let mut nested = VarianceWalk::default();
        self.walk_type_variance(
            type_node,
            parameter,
            VariancePolarity::Covariant,
            &mut nested,
            visited,
        );
        if nested.found() {
            walk.observe_invariant();
        }
    }

    fn walk_generic_arguments_variance(
        &self,
        name: &str,
        arguments: &[TypeNode],
        parameter: &str,
        polarity: VariancePolarity,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        for (index, argument) in arguments.iter().enumerate() {
            match self.generic_parameter_variance(name, index, visited) {
                TypeParameterVariance::Covariant => {
                    self.walk_type_variance(argument, parameter, polarity, walk, visited);
                }
                TypeParameterVariance::Contravariant => {
                    self.walk_type_variance(argument, parameter, polarity.flip(), walk, visited);
                }
                TypeParameterVariance::Invariant => {
                    self.walk_invariant_type_variance(argument, parameter, walk, visited);
                }
                TypeParameterVariance::Absent => {}
            }
        }
    }

    fn generic_parameter_variance(
        &self,
        name: &str,
        index: usize,
        visited: &mut HashSet<(String, String)>,
    ) -> TypeParameterVariance {
        let canonical = self.canonical_type_name(name).unwrap_or(name);
        let leaf = canonical.rsplit('.').next().unwrap_or(canonical);
        match leaf {
            "Promise" | "ReadonlyArray" | "Awaitable" | "Intersection" => {
                return TypeParameterVariance::Covariant;
            }
            "Array" | "Map" | "Set" => return TypeParameterVariance::Invariant,
            _ => {}
        }
        let Some(contract) = self.interfaces.get(canonical) else {
            return TypeParameterVariance::Invariant;
        };
        let Some(parameter) = contract.type_parameters.get(index) else {
            return TypeParameterVariance::Invariant;
        };
        self.interface_parameter_variance_with_visited(canonical, &parameter.name.name, visited)
    }

    fn walk_type_object_variance(
        &self,
        object: &TypeObject,
        parameter: &str,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        for member in &object.members {
            match &member.kind {
                TypeMemberKind::Property(property) => {
                    if property.readonly {
                        self.walk_type_variance(
                            &property.type_node,
                            parameter,
                            VariancePolarity::Covariant,
                            walk,
                            visited,
                        );
                    } else {
                        self.walk_invariant_type_variance(
                            &property.type_node,
                            parameter,
                            walk,
                            visited,
                        );
                    }
                }
                TypeMemberKind::Method(method)
                | TypeMemberKind::Getter(method)
                | TypeMemberKind::Setter(method) => {
                    if method
                        .type_parameters
                        .iter()
                        .any(|type_parameter| type_parameter.name.name == parameter)
                    {
                        continue;
                    }
                    for parameter_type in &method.parameters {
                        self.walk_type_variance(
                            &parameter_type.type_node,
                            parameter,
                            VariancePolarity::Contravariant,
                            walk,
                            visited,
                        );
                    }
                    if let Some(return_type) = &method.return_type {
                        self.walk_type_variance(
                            return_type,
                            parameter,
                            VariancePolarity::Covariant,
                            walk,
                            visited,
                        );
                    }
                }
                TypeMemberKind::IndexSignature(signature) => {
                    self.walk_type_variance(
                        &signature.parameter_type,
                        parameter,
                        VariancePolarity::Contravariant,
                        walk,
                        visited,
                    );
                    if signature.readonly {
                        self.walk_type_variance(
                            &signature.type_node,
                            parameter,
                            VariancePolarity::Covariant,
                            walk,
                            visited,
                        );
                    } else {
                        self.walk_invariant_type_variance(
                            &signature.type_node,
                            parameter,
                            walk,
                            visited,
                        );
                    }
                }
                TypeMemberKind::CallSignature(signature)
                | TypeMemberKind::ConstructSignature(signature) => {
                    self.walk_type_function_variance(signature, parameter, walk, visited);
                }
            }
        }
    }

    fn walk_type_match_variance(
        &self,
        match_expression: &TypeMatchExpression,
        parameter: &str,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        self.walk_invariant_type_variance(&match_expression.subject, parameter, walk, visited);
        for arm in &match_expression.arms {
            self.walk_invariant_type_variance(&arm.pattern, parameter, walk, visited);
            if let Some(guard) = &arm.guard {
                self.walk_invariant_type_variance(guard, parameter, walk, visited);
            }
            match &arm.body {
                TypeMatchArmBody::Type(type_node) => {
                    self.walk_invariant_type_variance(type_node, parameter, walk, visited);
                }
                TypeMatchArmBody::Block(block) => {
                    for statement in &block.statements {
                        let type_node = match statement {
                            TypeMatchBlockStatement::Yield { type_node, .. }
                            | TypeMatchBlockStatement::Return { type_node, .. }
                            | TypeMatchBlockStatement::Expression { type_node, .. } => type_node,
                        };
                        self.walk_invariant_type_variance(type_node, parameter, walk, visited);
                    }
                }
            }
        }
    }

    fn static_function_signature_assignable(
        &self,
        expected: &StaticFunctionSignature,
        actual: &StaticFunctionSignature,
    ) -> bool {
        if expected.is_construct != actual.is_construct {
            return false;
        }

        let expected_minimum = expected
            .parameters
            .iter()
            .take_while(|parameter| !parameter.optional && !parameter.is_rest)
            .count();
        let actual_minimum = actual
            .parameters
            .iter()
            .take_while(|parameter| !parameter.optional && !parameter.is_rest)
            .count();
        if actual_minimum > expected_minimum {
            return false;
        }

        let expected_maximum = static_function_maximum_arity(expected);
        let actual_maximum = static_function_maximum_arity(actual);
        match (expected_maximum, actual_maximum) {
            (Some(expected), Some(actual)) if actual < expected => return false,
            (Some(_), None) => {}
            (None, Some(_)) => return false,
            _ => {}
        }

        for (index, expected_parameter) in expected.parameters.iter().enumerate() {
            let actual_parameter = actual.parameters.get(index).or_else(|| {
                actual
                    .parameters
                    .last()
                    .filter(|parameter| parameter.is_rest)
            });
            let Some(actual_parameter) = actual_parameter else {
                if expected_parameter.optional {
                    continue;
                }
                return false;
            };
            if !self.static_types_compatible(actual_parameter.type_id, expected_parameter.type_id) {
                return false;
            }
        }

        matches!(
            self.types.get(expected.return_type),
            Some(StaticType::Void | StaticType::Undefined)
        ) || self.static_types_compatible(expected.return_type, actual.return_type)
    }

    fn check_runtime_target(&mut self, target: &TypeNode) {
        if !self.has_runtime_descriptor(
            target,
            self.scopes.len(),
            &HashSet::new(),
            &mut HashSet::new(),
        ) {
            self.diagnostics.push(Diagnostic::error_with_code(
                target.span,
                "runtime-check-unavailable",
                "this check requires a runtime type descriptor; use a runtime import and a checkable target type",
            ));
        }
    }

    fn unresolved_type_reference(&mut self, node: &TypeNode) -> Option<UnresolvedTypeReference> {
        let (root, name, arguments) = match &node.kind {
            TypeNodeKind::Named { name, arguments } => (&name.name, name.name.clone(), arguments),
            TypeNodeKind::Qualified { name, arguments } => (
                &name.segments.first()?.name,
                entity_name_key(name),
                arguments,
            ),
            TypeNodeKind::Parenthesized(inner) => return self.unresolved_type_reference(inner),
            _ => return None,
        };
        if self.is_type_parameter(root) {
            return None;
        }
        let binding = self.lookup_type_binding(root)?;
        let arguments = arguments
            .iter()
            .map(|argument| self.static_type_for_annotation(argument))
            .collect::<Option<Vec<_>>>()?;
        Some(UnresolvedTypeReference {
            declaration: binding.span,
            name,
            arguments,
        })
    }

    fn record_unresolved_value_type(&mut self, identifier: &Identifier, type_node: &TypeNode) {
        if let Some(reference) = self.unresolved_type_reference(type_node) {
            self.scopes
                .last_mut()
                .expect("scope exists")
                .unresolved_value_types
                .insert(identifier.name.clone(), reference);
        }
    }

    fn cast_preserves_unresolved_type(
        &mut self,
        expression: &Expression,
        target: &TypeNode,
    ) -> bool {
        let Some(identifier) = direct_identifier(expression) else {
            return false;
        };
        let Some(reference) = self.unresolved_type_reference(target) else {
            return false;
        };
        self.scopes
            .iter()
            .rev()
            .find(|scope| scope.values.contains_key(&identifier.name))
            .and_then(|scope| scope.unresolved_value_types.get(&identifier.name))
            == Some(&reference)
    }

    fn has_runtime_descriptor(
        &mut self,
        target: &TypeNode,
        scope_limit: usize,
        parameters: &HashSet<String>,
        expanding: &mut HashSet<String>,
    ) -> bool {
        let (root, name, arguments) = match &target.kind {
            TypeNodeKind::Named { name, arguments } => {
                if parameters.contains(&name.name) {
                    return arguments.is_empty();
                }
                (&name.name, name.name.clone(), arguments)
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let Some(root) = name.segments.first() else {
                    return false;
                };
                (&root.name, entity_name_key(name), arguments)
            }
            TypeNodeKind::Literal(_) => return true,
            TypeNodeKind::Parenthesized(inner)
            | TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::NamedTupleElement {
                type_node: inner, ..
            } => {
                return self.has_runtime_descriptor(inner, scope_limit, parameters, expanding);
            }
            TypeNodeKind::Tuple(elements) => {
                return elements.iter().all(|element| {
                    self.has_runtime_descriptor(element, scope_limit, parameters, expanding)
                });
            }
            _ => {
                return self
                    .static_type_for_annotation(target)
                    .is_some_and(|type_id| self.static_type_has_descriptor(type_id));
            }
        };
        let mut declaration_limit = scope_limit;
        for (index, scope) in self.scopes[..scope_limit].iter().enumerate().rev() {
            if scope.type_parameters.contains(root) {
                return name == *root && arguments.is_empty();
            }
            if scope.type_only_imports.contains(root) {
                return false;
            }
            if scope.types.contains_key(root) {
                declaration_limit = index + 1;
                break;
            }
        }
        if !arguments.iter().all(|argument| {
            self.has_runtime_descriptor(argument, scope_limit, parameters, expanding)
        }) {
            return false;
        }
        if let TypeNodeKind::Qualified { name, .. } = &target.kind {
            if let Some(export) = self
                .canonical_std_type_name(name)
                .and_then(stdlib::export_by_name)
            {
                return export.has_value();
            }
        }
        let scope = &self.scopes[declaration_limit - 1];
        let binding = scope
            .types
            .get(&name)
            .or_else(|| self.qualified_types.get(&name))
            .cloned();
        let canonical = binding
            .as_ref()
            .and_then(|binding| binding.canonical.as_deref())
            .unwrap_or(&name);
        let (formals, components) = if let Some(alias) = scope
            .type_aliases
            .get(&name)
            .or_else(|| self.qualified_type_aliases.get(canonical))
        {
            (alias.type_parameters.clone(), vec![alias.type_node.clone()])
        } else if let Some(interface) = self.transparent_interfaces.get(canonical) {
            (
                interface.type_parameters.clone(),
                interface.constraints.clone(),
            )
        } else if let Some(info) = self
            .enums
            .get(canonical)
            .filter(|info| !info.transparent_types.is_empty() && info.standard_name.is_none())
        {
            (info.type_parameters.clone(), info.transparent_types.clone())
        } else if let Some(class) = self.classes.get(canonical) {
            (class.type_parameters.clone(), Vec::new())
        } else if let Some(contract) = self
            .interfaces
            .get(canonical)
            .filter(|_| !self.type_computations.contains_key(canonical))
        {
            if !contract.call_signatures.is_empty() || !contract.construct_signatures.is_empty() {
                return false;
            }
            (contract.type_parameters.clone(), Vec::new())
        } else {
            if !arguments.is_empty()
                && stdlib::export_by_name(canonical).is_some_and(|export| export.has_type())
            {
                return true;
            }
            return self
                .static_type_for_annotation(target)
                .is_some_and(|type_id| self.static_type_has_descriptor(type_id))
                || binding.is_some_and(|binding| {
                    binding.kind == TypeBindingKind::Import && binding.canonical.is_none()
                });
        };
        if !expanding.insert(canonical.to_owned()) {
            return false;
        }
        let mut bound = HashSet::new();
        let available = formals.iter().enumerate().all(|(index, formal)| {
            let supplied = index < arguments.len()
                || formal.default.as_ref().is_some_and(|default| {
                    self.has_runtime_descriptor(default, declaration_limit, &bound, expanding)
                });
            bound.insert(formal.name.name.clone());
            supplied
        }) && components.iter().all(|component| {
            self.has_runtime_descriptor(component, declaration_limit, &bound, expanding)
        });
        expanding.remove(canonical);
        available
    }

    fn static_type_has_descriptor(&self, type_id: usize) -> bool {
        match self.types.get(type_id) {
            None | Some(StaticType::Unknown | StaticType::Void | StaticType::Function { .. }) => {
                false
            }
            Some(
                StaticType::Tuple(members)
                | StaticType::ReadonlyTuple(members)
                | StaticType::Intersection(members)
                | StaticType::Union(members)
                | StaticType::GenericClass {
                    arguments: members, ..
                }
                | StaticType::GenericInterface {
                    arguments: members, ..
                }
                | StaticType::GenericEnum {
                    arguments: members, ..
                },
            ) => members
                .iter()
                .all(|member| self.static_type_has_descriptor(*member)),
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                self.static_type_has_descriptor(*element)
            }
            Some(StaticType::Promise { value, error }) => {
                self.static_type_has_descriptor(*value) && self.static_type_has_descriptor(*error)
            }
            Some(_) => true,
        }
    }

    fn expand_cast_domain(&mut self, type_id: usize, expanding: &mut HashSet<String>) -> usize {
        let (name, arguments) = match self.types.get(type_id).cloned() {
            Some(StaticType::Enum(name)) => (name, Vec::new()),
            Some(StaticType::GenericEnum { name, arguments }) => (name, arguments),
            Some(StaticType::Union(members)) => {
                let expanded = members
                    .into_iter()
                    .map(|member| self.expand_cast_domain(member, expanding))
                    .collect::<Vec<_>>();
                return self.intern_union(expanded);
            }
            _ => return type_id,
        };
        if !expanding.insert(name.clone()) {
            return type_id;
        }
        let result = if let Some(members) = self.transparent_enum_member_types(&name, &arguments) {
            let members = members
                .into_iter()
                .map(|member| self.expand_cast_domain(member, expanding))
                .collect::<Vec<_>>();
            self.intern_union(members)
        } else {
            type_id
        };
        expanding.remove(&name);
        result
    }

    fn static_types_castable(&mut self, target_id: usize, source_id: usize) -> bool {
        if self.static_types_compatible(target_id, source_id) {
            return true;
        }
        let (Some(target), Some(source)) = (
            self.types.get(target_id).cloned(),
            self.types.get(source_id).cloned(),
        ) else {
            return true;
        };
        if matches!(target, StaticType::Never) {
            return false;
        }
        if self.static_types_compatible(source_id, target_id) {
            return true;
        }
        match (target, source) {
            (StaticType::Union(targets), _) => targets
                .iter()
                .any(|target| self.static_types_castable(*target, source_id)),
            (_, StaticType::Union(sources)) => sources
                .iter()
                .any(|source| self.static_types_castable(target_id, *source)),
            (StaticType::Intersection(targets), _) => targets
                .iter()
                .all(|target| self.static_types_castable(*target, source_id)),
            (_, StaticType::Intersection(sources)) => sources
                .iter()
                .all(|source| self.static_types_castable(target_id, *source)),
            (_, StaticType::Unknown) => true,
            (
                StaticType::Class(_)
                | StaticType::GenericClass { .. }
                | StaticType::Interface(_)
                | StaticType::GenericInterface { .. },
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
            )
            | (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::Class(_) | StaticType::GenericClass { .. },
            ) => !self.intersection_conflicts(target_id, source_id),
            _ => false,
        }
    }

    fn display_static_type(&self, type_id: usize) -> String {
        let Some(static_type) = self.types.get(type_id) else {
            return "<unknown>".to_owned();
        };
        match static_type {
            StaticType::Unknown => "unknown".to_owned(),
            StaticType::Never => "never".to_owned(),
            StaticType::Void => "void".to_owned(),
            StaticType::Object => "Object".to_owned(),
            StaticType::Function { signatures } => signatures
                .iter()
                .map(|signature| {
                    format!(
                        "({}) => {}",
                        signature
                            .parameters
                            .iter()
                            .map(|parameter| format!(
                                "{}{}",
                                if parameter.is_rest { "..." } else { "" },
                                self.display_static_type(parameter.type_id)
                            ))
                            .collect::<Vec<_>>()
                            .join(", "),
                        self.display_static_type(signature.return_type)
                    )
                })
                .collect::<Vec<_>>()
                .join(" | "),
            StaticType::Tuple(elements) => format!(
                "[{}]",
                elements
                    .iter()
                    .map(|element| self.display_static_type(*element))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            StaticType::ReadonlyTuple(elements) => format!(
                "readonly [{}]",
                elements
                    .iter()
                    .map(|element| self.display_static_type(*element))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            StaticType::Array(element) => {
                format!("Array<{}>", self.display_static_type(*element))
            }
            StaticType::ReadonlyArray(element) => {
                format!("ReadonlyArray<{}>", self.display_static_type(*element))
            }
            StaticType::Promise { value, error } => format!(
                "Promise<{}, {}>",
                self.display_static_type(*value),
                self.display_static_type(*error)
            ),
            StaticType::Class(name) | StaticType::Enum(name) => name.clone(),
            StaticType::GenericEnum { name, arguments } => format!(
                "{}<{}>",
                name,
                arguments
                    .iter()
                    .map(|argument| self.display_static_type(*argument))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            StaticType::GenericClass { name, arguments } => format!(
                "{}<{}>",
                name,
                arguments
                    .iter()
                    .map(|argument| self.display_static_type(*argument))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            StaticType::Interface(name) => name.clone(),
            StaticType::GenericInterface { name, arguments } => format!(
                "{}<{}>",
                name,
                arguments
                    .iter()
                    .map(|argument| self.display_static_type(*argument))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            StaticType::Intersection(members) => members
                .iter()
                .map(|member| self.display_static_type(*member))
                .collect::<Vec<_>>()
                .join(" & "),
            StaticType::Union(members) => members
                .iter()
                .map(|member| self.display_static_type(*member))
                .collect::<Vec<_>>()
                .join(" | "),
            StaticType::Boolean => "Boolean".to_owned(),
            StaticType::Number => "Number".to_owned(),
            StaticType::String => "String".to_owned(),
            StaticType::BigInt => "BigInt".to_owned(),
            StaticType::Symbol => "Symbol".to_owned(),
            StaticType::Null => "null".to_owned(),
            StaticType::Undefined => "undefined".to_owned(),
            StaticType::Literal(StaticLiteral::Number(value)) => value.clone(),
            StaticType::Literal(StaticLiteral::String(value)) => format!("{value:?}"),
            StaticType::Literal(StaticLiteral::Boolean(value)) => value.to_string(),
            StaticType::Literal(StaticLiteral::BigInt(value)) => value.clone(),
        }
    }

    fn check_expression_assignable(
        &mut self,
        expected: Option<usize>,
        expression: &Expression,
        span: Span,
        code: &str,
        subject: &str,
    ) {
        let Some(expected) = expected else {
            return;
        };
        self.check_constructor_interface_static_members(expected, expression, code, subject);
        if self
            .check_tagged_enum_constructor_against_type(expected, expression, span, code, subject)
        {
            return;
        }
        if self.expression_satisfies_callable_interface(expected, expression) {
            return;
        }
        if let ExpressionKind::ArrayLiteral(elements) = &expression.kind {
            if self.check_array_literal_against_type(expected, elements, span, code, subject) {
                return;
            }
        }
        if let ExpressionKind::Match(match_expression) = &expression.kind {
            let cache_key = (match_expression.span.start, match_expression.span.end);
            let Some(info) = self.match_value_cache.get(&cache_key).cloned() else {
                return;
            };
            if info.missing {
                self.report_match_missing_value(&info);
                return;
            }
            if let Some(actual) = self.first_incompatible_match_value(expected, None, &info) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "{subject} expects `{}`, but a match arm receives `{}`",
                        self.display_static_type(expected),
                        self.display_static_type(actual)
                    ),
                ));
            }
            return;
        }
        let Some(actual) = self.static_type_for_expression(expression) else {
            return;
        };
        if self.static_types_compatible(expected, actual) {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            code,
            format!(
                "{subject} expects `{}`, but received `{}`",
                self.display_static_type(expected),
                self.display_static_type(actual)
            ),
        ));
    }

    fn static_array_literal_accepts_type(
        &mut self,
        expected: usize,
        expression: &Expression,
    ) -> bool {
        let ExpressionKind::ArrayLiteral(elements) = &expression.kind else {
            return false;
        };
        let diagnostic_start = self.diagnostics.len();
        let accepted = self.check_array_literal_against_type(
            expected,
            elements,
            expression.span,
            "argument-type",
            "argument",
        );
        let clean = self.diagnostics.len() == diagnostic_start;
        self.diagnostics.truncate(diagnostic_start);
        accepted && clean
    }

    fn expression_satisfies_callable_interface(
        &mut self,
        expected: usize,
        expression: &Expression,
    ) -> bool {
        let ExpressionKind::Identifier(identifier) = &expression.kind else {
            return false;
        };
        let Some(binding) = self.lookup(&identifier.name) else {
            return false;
        };
        let Some(contracts) = self.lookup_function_contracts(&identifier.name) else {
            return false;
        };
        if binding.kind != BindingKind::Function {
            return false;
        }
        self.interface_accepts_function_contracts(expected, &contracts)
    }

    fn check_return_assignable(&mut self, expression: &Expression) {
        let context = self.context();
        let Some(expected) = context.return_type else {
            return;
        };
        self.check_constructor_interface_static_members(
            expected,
            expression,
            "return-type-mismatch",
            "return value",
        );
        if self.check_tagged_enum_constructor_against_type(
            expected,
            expression,
            expression.span,
            "return-type-mismatch",
            "return value",
        ) {
            return;
        }
        if let ExpressionKind::ArrayLiteral(elements) = &expression.kind {
            if self.check_array_literal_against_type(
                expected,
                elements,
                expression.span,
                "return-type-mismatch",
                "return value",
            ) {
                return;
            }
        }
        if let ExpressionKind::Match(match_expression) = &expression.kind {
            let cache_key = (match_expression.span.start, match_expression.span.end);
            let Some(info) = self.match_value_cache.get(&cache_key).cloned() else {
                return;
            };
            if info.missing {
                self.report_match_missing_value(&info);
                return;
            }
            if let Some(actual) =
                self.first_incompatible_match_value(expected, context.return_promise_type, &info)
            {
                let mut expected_display = self.display_static_type(expected);
                if let Some(promise) = context.return_promise_type {
                    expected_display = format!(
                        "{expected_display} or {}",
                        self.display_static_type(promise)
                    );
                }
                self.diagnostics.push(Diagnostic::error_with_code(
                    expression.span,
                    "return-type-mismatch",
                    format!(
                        "return value expects `{expected_display}`, but a match arm receives `{}`",
                        self.display_static_type(actual)
                    ),
                ));
            }
            return;
        }
        let Some(actual) = self.static_type_for_expression(expression) else {
            return;
        };
        if self.static_types_compatible(expected, actual)
            || context
                .return_promise_type
                .is_some_and(|promise| self.static_types_compatible(promise, actual))
        {
            return;
        }
        let mut expected_display = self.display_static_type(expected);
        if let Some(promise) = context.return_promise_type {
            expected_display = format!(
                "{expected_display} or {}",
                self.display_static_type(promise)
            );
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            expression.span,
            "return-type-mismatch",
            format!(
                "return value expects `{expected_display}`, but received `{}`",
                self.display_static_type(actual)
            ),
        ));
    }

    fn check_array_literal_against_type(
        &mut self,
        expected: usize,
        elements: &[ArrayElement],
        span: Span,
        code: &str,
        subject: &str,
    ) -> bool {
        let Some(expected_type) = self.types.get(expected).cloned() else {
            return false;
        };
        match expected_type {
            StaticType::Union(members) => {
                let diagnostic_start = self.diagnostics.len();
                for member in members {
                    if self.check_array_literal_against_type(member, elements, span, code, subject)
                        && self.diagnostics.len() == diagnostic_start
                    {
                        return true;
                    }
                    self.diagnostics.truncate(diagnostic_start);
                }
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "{subject} expects `{}`, but received an array literal with {} element(s)",
                        self.display_static_type(expected),
                        elements.len()
                    ),
                ));
                true
            }
            StaticType::Array(element_type) | StaticType::ReadonlyArray(element_type) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => self.check_expression_assignable(
                            Some(element_type),
                            expression,
                            expression.span,
                            code,
                            subject,
                        ),
                        ArrayElement::Spread(spread) => match self.spread_expansion(spread) {
                            SpreadExpansion::Exact(elements) => {
                                for actual in elements {
                                    self.check_spread_element_assignable(
                                        element_type,
                                        actual,
                                        spread.span,
                                        code,
                                        subject,
                                    );
                                }
                            }
                            SpreadExpansion::Sequence(actual) => self
                                .check_spread_element_assignable(
                                    element_type,
                                    actual,
                                    spread.span,
                                    code,
                                    subject,
                                ),
                            SpreadExpansion::Unknown => {}
                            SpreadExpansion::Invalid(_) => {}
                        },
                        ArrayElement::Hole => {
                            let undefined = self.intern_type(StaticType::Undefined);
                            if !self.static_types_compatible(element_type, undefined) {
                                self.diagnostics.push(Diagnostic::error_with_code(
                                    span,
                                    code,
                                    format!(
                                        "{subject} expects `{}`, but received a sparse array hole",
                                        self.display_static_type(element_type)
                                    ),
                                ));
                            }
                        }
                    }
                }
                true
            }
            StaticType::Tuple(element_types) | StaticType::ReadonlyTuple(element_types) => {
                let mut entries = Vec::new();
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            entries.push(ArrayLiteralEntry::Expression(expression));
                        }
                        ArrayElement::Spread(spread) => match self.spread_expansion(spread) {
                            SpreadExpansion::Exact(elements) => {
                                entries.extend(elements.into_iter().map(|type_id| {
                                    ArrayLiteralEntry::Type {
                                        type_id,
                                        span: spread.span,
                                    }
                                }));
                            }
                            SpreadExpansion::Invalid(_) | SpreadExpansion::Unknown => return true,
                            SpreadExpansion::Sequence(_) => return false,
                        },
                        ArrayElement::Hole => {
                            entries.push(ArrayLiteralEntry::Hole(span));
                        }
                    }
                }
                if element_types.len() != entries.len() {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        code,
                        format!(
                            "{subject} expects `{}`, but received an array literal with {} element(s)",
                            self.display_static_type(expected),
                            entries.len()
                        ),
                    ));
                    return true;
                }
                for (expected_element, entry) in element_types.into_iter().zip(entries) {
                    match entry {
                        ArrayLiteralEntry::Expression(expression) => self
                            .check_expression_assignable(
                                Some(expected_element),
                                expression,
                                expression.span,
                                code,
                                subject,
                            ),
                        ArrayLiteralEntry::Type { type_id, span } => {
                            self.check_spread_element_assignable(
                                expected_element,
                                type_id,
                                span,
                                code,
                                subject,
                            );
                        }
                        ArrayLiteralEntry::Hole(hole_span) => {
                            let undefined = self.intern_type(StaticType::Undefined);
                            if !self.static_types_compatible(expected_element, undefined) {
                                self.diagnostics.push(Diagnostic::error_with_code(
                                    hole_span,
                                    code,
                                    format!(
                                        "{subject} expects `{}`, but received a sparse array hole",
                                        self.display_static_type(expected_element)
                                    ),
                                ));
                            }
                        }
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn check_spread_element_assignable(
        &mut self,
        expected: usize,
        actual: usize,
        span: Span,
        code: &str,
        subject: &str,
    ) {
        if self.static_types_compatible(expected, actual) {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            code,
            format!(
                "{subject} expects `{}`, but a spread element receives `{}`",
                self.display_static_type(expected),
                self.display_static_type(actual)
            ),
        ));
    }

    fn check_constructor_interface_static_members(
        &mut self,
        expected: usize,
        expression: &Expression,
        code: &str,
        subject: &str,
    ) -> bool {
        let Some(expected_type) = self.types.get(expected).cloned() else {
            return true;
        };
        let Some((contract, substitutions)) = self.interface_contract_instance(&expected_type)
        else {
            return true;
        };
        if contract.construct_signatures.is_empty()
            || (contract.static_properties.is_empty() && contract.static_methods.is_empty())
        {
            return true;
        }
        let class_name = direct_identifier(expression)
            .and_then(|identifier| self.value_class_name(&identifier.name))
            .or_else(|| {
                let type_id = self.static_type_for_expression(expression)?;
                let StaticType::Function { signatures } = self.types.get(type_id)? else {
                    return None;
                };
                signatures.first()?.constructor_owner.clone()
            });
        let Some(class_name) = class_name else {
            return true;
        };
        let Some(info) = self.classes.get(&class_name).cloned() else {
            return true;
        };

        for (member_name, expected_property) in &contract.static_properties {
            if member_name == "prototype" {
                continue;
            }
            let Some(actual_property) = info.static_properties.get(member_name) else {
                if expected_property.optional {
                    continue;
                }
                self.diagnostics.push(Diagnostic::error_with_code(
                    expression.span,
                    code,
                    format!(
                        "{subject} expects static member `{class_name}.{member_name}` from `{}`, but it is missing",
                        self.display_static_type(expected)
                    ),
                ));
                continue;
            };
            if !expected_property.readonly && actual_property.readonly {
                self.diagnostics.push(Diagnostic::error_with_code(
                    expression.span,
                    code,
                    format!("{subject} expects mutable static member `{class_name}.{member_name}`"),
                ));
                continue;
            }
            let Some(expected_type) = expected_property.type_node.as_ref().and_then(|type_node| {
                self.static_type_for_annotation_inner(
                    type_node,
                    &substitutions,
                    &mut HashSet::new(),
                )
            }) else {
                continue;
            };
            let actual_type = match &actual_property.type_node {
                Some(type_node) => self.static_type_for_annotation(type_node),
                None => actual_property
                    .initializer
                    .as_ref()
                    .and_then(|initializer| self.static_type_for_expression(initializer)),
            };
            let Some(actual_type) = actual_type else {
                continue;
            };
            if self.static_types_compatible(expected_type, actual_type)
                && (expected_property.readonly
                    || self.static_types_compatible(actual_type, expected_type))
            {
                continue;
            }
            self.diagnostics.push(Diagnostic::error_with_code(
                expression.span,
                code,
                format!(
                    "{subject} expects static member `{class_name}.{member_name}` of type `{}`, but received `{}`",
                    self.display_static_type(expected_type),
                    self.display_static_type(actual_type)
                ),
            ));
        }

        for (member_name, expected_methods) in &contract.static_methods {
            let Some(actual_methods) = info.static_methods.get(member_name) else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    expression.span,
                    code,
                    format!(
                        "{subject} expects static method `{class_name}.{member_name}` from `{}`, but it is missing",
                        self.display_static_type(expected)
                    ),
                ));
                continue;
            };
            for expected_method in expected_methods {
                if self.interface_method_compatibility(
                    expected_method,
                    actual_methods,
                    &substitutions,
                ) == ContractCompatibility::Mismatch
                {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        expression.span,
                        code,
                        format!(
                            "{subject} expects static method `{class_name}.{member_name}` to satisfy `{}`",
                            self.display_static_type(expected)
                        ),
                    ));
                }
            }
        }
        true
    }

    fn first_incompatible_match_value(
        &self,
        expected: usize,
        alternate: Option<usize>,
        info: &MatchValueInfo,
    ) -> Option<usize> {
        info.values.iter().copied().find(|actual| {
            !matches!(self.types.get(*actual), Some(StaticType::Never))
                && !self.static_types_compatible(expected, *actual)
                && !alternate
                    .is_some_and(|alternate| self.static_types_compatible(alternate, *actual))
        })
    }

    fn report_match_missing_value(&mut self, info: &MatchValueInfo) {
        let Some(span) = info.missing_span else {
            return;
        };
        if self
            .reported_match_value_errors
            .insert((span.start, span.end))
        {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "match-missing-value",
                "a match arm that can complete normally does not produce a value",
            ));
        }
    }

    fn current_scope_contains(&self, name: &str) -> bool {
        self.scopes
            .last()
            .is_some_and(|scope| scope.values.contains_key(name))
    }

    fn context(&self) -> Context {
        *self.contexts.last().expect("context exists")
    }

    fn push_context(&mut self, context: Context) {
        self.contexts.push(context);
    }

    fn pop_context(&mut self) {
        self.contexts.pop();
    }

    fn push_class_context(
        &mut self,
        name: &str,
        readonly_initialization: bool,
        is_static: bool,
        is_constructor: bool,
    ) {
        self.class_contexts.push(ClassContext {
            name: name.to_owned(),
            readonly_initialization,
            is_static,
            is_constructor,
        });
    }

    fn pop_class_context(&mut self) {
        self.class_contexts.pop();
    }

    fn class_context(&self) -> Option<&ClassContext> {
        self.class_contexts.last()
    }

    fn resolve_statement(&mut self, statement: &Statement, is_module_scope: bool) {
        match &statement.kind {
            StatementKind::Import(import) => {
                if !is_module_scope {
                    self.diagnostics.push(Diagnostic::error(
                        statement.span,
                        "import declarations are only allowed at module top level",
                    ));
                }
                self.initialize_import(import);
            }
            StatementKind::Export(export) => {
                if !is_module_scope {
                    self.diagnostics.push(Diagnostic::error(
                        statement.span,
                        "export declarations are only allowed at module top level",
                    ));
                    return;
                }
                self.resolve_export(export);
            }
            StatementKind::Function(function) => {
                if !function.name.name.is_empty()
                    && !self.current_scope_contains(&function.name.name)
                {
                    self.declare_function(function);
                }
                self.resolve_function(function);
            }
            StatementKind::Class(class) => {
                if !class.name.name.is_empty() {
                    self.ensure_declared_initialized(&class.name, BindingKind::Class);
                }
                self.resolve_class(class);
            }
            StatementKind::Enum(enum_declaration) => {
                self.ensure_declared_initialized(&enum_declaration.name, BindingKind::Enum);
                self.resolve_enum(enum_declaration);
            }
            StatementKind::Interface(interface) => {
                self.push_scope();
                self.resolve_type_parameters(&interface.type_parameters);
                for parent in &interface.extends {
                    self.resolve_type_node(parent);
                }
                for member in &interface.members {
                    if let InterfaceMemberKind::TypeAlias(type_alias) = &member.kind {
                        let declared = self.declare_type_name(
                            &type_alias.name,
                            TypeBindingKind::TypeAlias,
                            Some(type_parameter_arity(&type_alias.type_parameters)),
                        );
                        if declared {
                            self.record_type_alias(type_alias);
                            self.record_generic_type_parameters(
                                &type_alias.name.name,
                                &type_alias.type_parameters,
                            );
                        }
                    }
                }
                for member in &interface.members {
                    if let InterfaceMemberKind::TypeAlias(type_alias) = &member.kind {
                        self.resolve_type_alias(type_alias);
                    }
                }
                for member in &interface.members {
                    if let InterfaceMemberKind::Method(method)
                    | InterfaceMemberKind::Getter(method)
                    | InterfaceMemberKind::Setter(method) = &member.kind
                    {
                        if let Some(body) = &method.body {
                            let inferred_return = self.resolve_callable(
                                &method.type_parameters,
                                &method.parameters,
                                method.return_type.as_ref(),
                                &body.statements,
                                true,
                                method.is_async,
                                method.is_generator,
                            );
                            if let (Some(inferred_return), Some(name)) =
                                (inferred_return, member_name_key(&method.name))
                            {
                                self.set_method_inferred_return(
                                    &interface.name.name,
                                    &name,
                                    false,
                                    method.span,
                                    inferred_return,
                                );
                            }
                            self.check_return_paths(
                                method.span,
                                method.return_type.as_ref(),
                                &body.statements,
                                method.is_async,
                                method.is_generator,
                                false,
                            );
                        } else {
                            self.resolve_interface_member_signature(method);
                        }
                    } else {
                        self.resolve_interface_member_types(member);
                    }
                }
                self.pop_scope();
            }
            StatementKind::TypeAlias(type_alias) => self.resolve_type_alias(type_alias),
            StatementKind::Namespace(namespace) => {
                if let Some(segment) = namespace.name.segments.first() {
                    self.ensure_declared_initialized(segment, BindingKind::Namespace);
                }
                let previous_path_len = self.namespace_path.len();
                self.namespace_path.extend(
                    namespace
                        .name
                        .segments
                        .iter()
                        .map(|segment| segment.name.clone()),
                );
                self.push_scope();
                self.predeclare_scope_bindings(&namespace.body);
                for statement in &namespace.body {
                    self.resolve_statement(statement, true);
                }
                self.resolve_export_lists(&namespace.body);
                self.pop_scope();
                self.namespace_path.truncate(previous_path_len);
            }
            StatementKind::Annotation(annotation) => {
                self.declare(&annotation.name, BindingKind::Annotation, true);
                if let Some(constructor) = &annotation.constructor {
                    self.resolve_callable(
                        &[],
                        &constructor.parameters,
                        None,
                        &constructor.body.statements,
                        true,
                        false,
                        false,
                    );
                }
            }
            StatementKind::Macro(macro_declaration) => {
                self.declare(&macro_declaration.name, BindingKind::Function, true);
                self.resolve_callable(
                    &macro_declaration.type_parameters,
                    &macro_declaration.parameters,
                    macro_declaration.return_type.as_ref(),
                    &macro_declaration.body.statements,
                    false,
                    false,
                    false,
                );
                self.check_return_paths(
                    macro_declaration.span,
                    macro_declaration.return_type.as_ref(),
                    &macro_declaration.body.statements,
                    false,
                    false,
                    false,
                );
            }
            StatementKind::DeclareGlobal(declare_global) => {
                self.push_scope();
                for statement in &declare_global.body {
                    if !self.is_injected_global_interface(statement) {
                        self.predeclare_statement_binding(statement);
                    }
                }
                for statement in &declare_global.body {
                    self.resolve_statement(statement, true);
                }
                self.resolve_export_lists(&declare_global.body);
                self.pop_scope();
            }
            StatementKind::Variable(variable) => self.resolve_variable(variable),
            StatementKind::Return(return_statement) => {
                if !self.context().returns_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        return_statement.span,
                        "`return` is only allowed inside a function or arrow function",
                    ));
                }
                if return_statement.argument.is_none() && self.context().return_value_required {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        return_statement.span,
                        "missing-return-value",
                        "a `return` statement in this function must produce a value",
                    ));
                }
                if let Some(argument) = &return_statement.argument {
                    self.resolve_expression(argument);
                    self.check_return_assignable(argument);
                    if let Some(type_id) = self.static_type_for_expression(argument) {
                        self.record_promise_errors(type_id, false);
                    }
                }
            }
            StatementKind::If(if_statement) => {
                self.resolve_expression(&if_statement.condition);
                self.resolve_statement(&if_statement.then_branch, false);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.resolve_statement(else_branch, false);
                }
            }
            StatementKind::While(while_statement) => {
                self.resolve_expression(&while_statement.condition);
                self.resolve_loop_body(&while_statement.body);
            }
            StatementKind::DoWhile(do_while_statement) => {
                self.resolve_loop_body(&do_while_statement.body);
                self.resolve_expression(&do_while_statement.condition);
            }
            StatementKind::For(for_statement) => {
                self.push_scope();
                if let Some(initializer) = &for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => self.resolve_variable(variable),
                        ForInitializer::Expression(expression) => {
                            self.resolve_expression(expression);
                        }
                    }
                }
                if let Some(condition) = &for_statement.condition {
                    self.resolve_expression(condition);
                }
                if let Some(update) = &for_statement.update {
                    self.resolve_expression(update);
                }
                self.resolve_loop_body(&for_statement.body);
                self.pop_scope();
            }
            StatementKind::ForIn(for_in_statement) => {
                self.resolve_expression(&for_in_statement.expression);
                self.push_scope();
                let key_type = Some(self.intern_type(StaticType::String));
                self.resolve_for_each_binding(&for_in_statement.binding, key_type);
                self.resolve_loop_body(&for_in_statement.body);
                self.pop_scope();
            }
            StatementKind::ForOf(for_of_statement) => {
                if for_of_statement.is_await && !self.context().await_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        for_of_statement.span,
                        "`for await` is only allowed at module top level or inside an async function",
                    ));
                }
                self.resolve_expression(&for_of_statement.expression);
                let source_type = self.static_type_for_expression(&for_of_statement.expression);
                let element_type = source_type.and_then(|source_type| {
                    match self.for_of_element_type(source_type, for_of_statement.is_await) {
                        Ok((element_type, error_type)) => {
                            if for_of_statement.is_await {
                                if let Some(error_type) = error_type {
                                    let value = self.intern_type(StaticType::Void);
                                    let promise = self.intern_type(StaticType::Promise {
                                        value,
                                        error: error_type,
                                    });
                                    self.record_promise_errors(promise, true);
                                }
                            }
                            Some(element_type)
                        }
                        Err(ForOfFailure::Asynchronous) => {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                for_of_statement.expression.span,
                                "for-of-not-iterable",
                                "for...of requires a synchronously iterable value; asynchronous iteration requires `for await...of`",
                            ));
                            None
                        }
                        Err(ForOfFailure::NotIterable) => {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                for_of_statement.expression.span,
                                "for-of-not-iterable",
                                "for...of requires a value implementing Iterable or Iterator via the structured iterator()/next() protocol",
                            ));
                            None
                        }
                    }
                });
                self.push_scope();
                self.resolve_for_each_binding(&for_of_statement.binding, element_type);
                self.resolve_loop_body(&for_of_statement.body);
                self.pop_scope();
            }
            StatementKind::Break(break_statement) => {
                if !self.context().break_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        break_statement.span,
                        "`break` is only allowed inside a loop",
                    ));
                }
            }
            StatementKind::Continue(continue_statement) => {
                if !self.context().continue_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        continue_statement.span,
                        "`continue` is only allowed inside a loop",
                    ));
                }
            }
            StatementKind::Try(try_statement) => self.resolve_try(try_statement),
            StatementKind::Using(using_statement) => {
                if using_statement.is_await && !self.context().await_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        using_statement.span,
                        "`await using` is only allowed at module top level or inside an async function",
                    ));
                }
                for declaration in &using_statement.declarations {
                    if !self.current_scope_contains(&declaration.name.name) {
                        self.declare(&declaration.name, BindingKind::Const, false);
                    }
                    if let Some(type_node) = &declaration.type_node {
                        self.resolve_type_node(type_node);
                        let type_id = self.static_type_for_annotation(type_node);
                        self.set_binding_type(&declaration.name.name, type_id);
                    }
                }
                for declaration in &using_statement.declarations {
                    self.resolve_expression(&declaration.initializer);
                    if declaration.type_node.is_none() {
                        let inferred = self.static_type_for_expression(&declaration.initializer);
                        self.set_binding_type(&declaration.name.name, inferred);
                    }
                    self.initialize_binding_if_kind(&declaration.name, BindingKind::Const);
                    self.check_using_resource(declaration, using_statement.is_await);
                    if using_statement.is_await {
                        if let Some(error) = self.using_release_error_type(declaration) {
                            self.record_await_using_release_error(error);
                        }
                    }
                }
            }
            StatementKind::Block(block) => self.resolve_block(block),
            StatementKind::Expression(expression_statement) => {
                self.resolve_expression(&expression_statement.expression);
            }
            StatementKind::Empty => {}
        }
    }

    fn resolve_export(&mut self, export: &ExportDeclaration) {
        match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                self.resolve_statement(inner, true);
            }
            ExportKind::DefaultExpression(expression) => {
                self.resolve_expression(expression);
            }
            ExportKind::Named { .. } | ExportKind::All { .. } => {}
        }
    }

    fn resolve_variable(&mut self, variable: &VariableStatement) {
        let kind = match variable.kind {
            VariableKind::Let => BindingKind::Let,
            VariableKind::Const => BindingKind::Const,
        };
        for declaration in &variable.declarations {
            self.ensure_binding_pattern_declared(&declaration.pattern, kind);
        }

        for declaration in &variable.declarations {
            if let Some(type_node) = &declaration.type_node {
                self.resolve_type_node(type_node);
            }
            let declared_type = match &declaration.type_node {
                Some(type_node) => self.static_type_for_annotation(type_node),
                None => None,
            };
            if let Some(initializer) = &declaration.initializer {
                if let ExpressionKind::Arrow(arrow) = &initializer.kind {
                    let contextual_function = declared_type.filter(|type_id| {
                        matches!(self.types.get(*type_id), Some(StaticType::Function { .. }))
                    });
                    self.resolve_arrow(arrow, contextual_function);
                } else {
                    self.resolve_expression(initializer);
                }
                self.check_expression_assignable(
                    declared_type,
                    initializer,
                    initializer.span,
                    "initializer-type-mismatch",
                    "initializer",
                );
            } else {
                if matches!(declaration.pattern, BindingPattern::Array(_)) {
                    self.diagnostics.push(Diagnostic::error(
                        declaration.span,
                        "array destructuring declarations require an initializer",
                    ));
                }
                if variable.kind == VariableKind::Const {
                    self.diagnostics.push(Diagnostic::error(
                        declaration.span,
                        "`const` declarations require an initializer",
                    ));
                }
            }

            self.initialize_binding_pattern(&declaration.pattern);
            if let Some(identifier) = declaration.pattern.as_identifier() {
                let inferred_type = if declaration.type_node.is_none() {
                    declaration.initializer.as_ref().and_then(|initializer| {
                        let widened = self.static_type_for_expression(initializer);
                        if variable.kind == VariableKind::Const {
                            self.static_literal_type_for_expression(initializer)
                                .or(widened)
                        } else {
                            widened.map(|type_id| self.widen_literal_type(type_id))
                        }
                    })
                } else {
                    None
                };
                self.set_binding_type(&identifier.name, declared_type.or(inferred_type));
                if declared_type.is_none() {
                    if let Some(type_node) = &declaration.type_node {
                        self.record_unresolved_value_type(identifier, type_node);
                    }
                }
            }
            self.resolve_binding_pattern_defaults(&declaration.pattern);
        }
    }

    fn resolve_for_each_binding(
        &mut self,
        binding: &ForEachBinding,
        inferred_element_type: Option<usize>,
    ) {
        match binding {
            ForEachBinding::Variable(variable) => {
                let kind = match variable.kind {
                    VariableKind::Let => BindingKind::Let,
                    VariableKind::Const => BindingKind::Const,
                };
                for declaration in &variable.declarations {
                    self.ensure_binding_pattern_declared(&declaration.pattern, kind);
                }
                for declaration in &variable.declarations {
                    if let Some(type_node) = &declaration.type_node {
                        self.resolve_type_node(type_node);
                        let type_id = self.static_type_for_annotation(type_node);
                        self.apply_for_each_binding_type(&declaration.pattern, type_id);
                    } else {
                        self.apply_for_each_binding_type(
                            &declaration.pattern,
                            inferred_element_type,
                        );
                    }
                    if let Some(initializer) = &declaration.initializer {
                        self.diagnostics.push(Diagnostic::error(
                            declaration.span,
                            "for...in and for...of declarations cannot have an initializer",
                        ));
                        self.resolve_expression(initializer);
                    }
                    self.initialize_binding_pattern(&declaration.pattern);
                }
            }
            ForEachBinding::Expression(expression) => {
                self.check_assignment_target(expression);
                self.resolve_expression(expression);
            }
        }
    }

    fn apply_for_each_binding_type(
        &mut self,
        pattern: &BindingPattern,
        element_type: Option<usize>,
    ) {
        let Some(element_type) = element_type else {
            return;
        };
        match pattern {
            BindingPattern::Identifier(identifier) => {
                self.set_binding_type(&identifier.name, Some(element_type));
            }
            BindingPattern::Array(array) => {
                let tuple = match self.types.get(element_type).cloned() {
                    Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                        Some(elements)
                    }
                    _ => None,
                };
                let array_element = match self.types.get(element_type).cloned() {
                    Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                        Some(element)
                    }
                    _ => None,
                };
                for (index, pattern_element) in array.elements.iter().enumerate() {
                    match pattern_element {
                        ArrayBindingElement::Binding { pattern, .. } => {
                            let item = tuple
                                .as_ref()
                                .and_then(|elements| elements.get(index).copied())
                                .or(array_element);
                            self.apply_for_each_binding_type(pattern, item);
                        }
                        ArrayBindingElement::Rest(rest) => {
                            let rest_type = array_element
                                .map(|element| self.intern_type(StaticType::Array(element)));
                            self.apply_for_each_binding_type(&rest.pattern, rest_type);
                        }
                        ArrayBindingElement::Hole(_) => {}
                    }
                }
            }
        }
    }

    fn for_of_element_type(
        &mut self,
        source_type: usize,
        is_await: bool,
    ) -> Result<(usize, Option<usize>), ForOfFailure> {
        let source_error = if is_await {
            self.compute_awaited_standard_type(source_type, true, &mut HashSet::new())
        } else {
            None
        };
        let source_type = if is_await {
            self.awaited_type(source_type).unwrap_or(source_type)
        } else {
            source_type
        };
        let element = self
            .iteration_source_element(source_type, &mut HashSet::new())
            .or_else(|| {
                if is_await {
                    self.iteration_iterator_element(source_type, &mut HashSet::new())
                } else {
                    None
                }
            })
            .ok_or(ForOfFailure::NotIterable)?;
        if !is_await && element.semantics != IterationSemantics::Sync {
            return Err(ForOfFailure::Asynchronous);
        }
        let element_type = if is_await {
            self.awaited_type(element.element_type)
                .unwrap_or(element.element_type)
        } else {
            element.element_type
        };
        let error_type = if is_await {
            let mut errors = Vec::new();
            if let Some(source_error) = source_error {
                errors.push(source_error);
            }
            if let Some(element_error) = element.error_type {
                errors.push(element_error);
            }
            self.union_non_never_types(errors)
        } else {
            None
        };
        Ok((element_type, error_type))
    }

    fn iteration_source_element(
        &mut self,
        source_type: usize,
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let key = format!("source:{}", self.static_type_key_for_id(source_type));
        if !visited.insert(key.clone()) {
            return None;
        }
        let result = self.iteration_source_element_inner(source_type, visited);
        visited.remove(&key);
        result
    }

    fn iteration_source_element_inner(
        &mut self,
        source_type: usize,
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        match self.types.get(source_type).cloned()? {
            StaticType::Array(element) | StaticType::ReadonlyArray(element) => {
                Some(IterationElement {
                    element_type: element,
                    semantics: IterationSemantics::Sync,
                    error_type: None,
                })
            }
            StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)
                if elements.is_empty() =>
            {
                Some(IterationElement {
                    element_type: self.intern_type(StaticType::Never),
                    semantics: IterationSemantics::Sync,
                    error_type: None,
                })
            }
            StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements) => {
                Some(IterationElement {
                    element_type: self.intern_union(elements),
                    semantics: IterationSemantics::Sync,
                    error_type: None,
                })
            }
            StaticType::String | StaticType::Literal(StaticLiteral::String(_)) => {
                Some(IterationElement {
                    element_type: self.intern_type(StaticType::String),
                    semantics: IterationSemantics::Sync,
                    error_type: None,
                })
            }
            StaticType::Union(members) => {
                let mut result = None;
                for member in members {
                    let next = self.iteration_source_element(member, visited)?;
                    result = Some(match result {
                        Some(previous) => self.combine_iteration_elements(previous, next),
                        None => next,
                    });
                }
                result
            }
            StaticType::GenericInterface { name, arguments } => {
                if let Some(protocol) = self.std_iteration_protocol_name(&name) {
                    return match protocol {
                        "Iterable" | "Generator" => {
                            self.std_iteration_element(protocol, &arguments)
                        }
                        _ => None,
                    };
                }
                self.interface_iteration_source(&name, &arguments, visited)
            }
            StaticType::Interface(name) => {
                if let Some(protocol) = self.std_iteration_protocol_name(&name) {
                    return match protocol {
                        "Iterable" | "Generator" => self.std_iteration_element(protocol, &[]),
                        _ => None,
                    };
                }
                self.interface_iteration_source(&name, &[], visited)
            }
            StaticType::Class(name) => self.class_iteration_source(&name, &[], visited),
            StaticType::GenericClass { name, arguments } => {
                self.class_iteration_source(&name, &arguments, visited)
            }
            _ => None,
        }
    }

    fn iteration_iterator_element(
        &mut self,
        iterator_type: usize,
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let key = format!("iterator:{}", self.static_type_key_for_id(iterator_type));
        if !visited.insert(key.clone()) {
            return None;
        }
        let result = self.iteration_iterator_element_inner(iterator_type, visited);
        visited.remove(&key);
        result
    }

    fn iteration_iterator_element_inner(
        &mut self,
        iterator_type: usize,
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        match self.types.get(iterator_type).cloned()? {
            StaticType::Union(members) => {
                let mut result = None;
                for member in members {
                    let next = self.iteration_iterator_element(member, visited)?;
                    result = Some(match result {
                        Some(previous) => self.combine_iteration_elements(previous, next),
                        None => next,
                    });
                }
                result
            }
            StaticType::GenericInterface { name, arguments } => {
                if let Some(protocol) = self.std_iteration_protocol_name(&name) {
                    return match protocol {
                        "Iterator" | "Generator" => {
                            self.std_iteration_element(protocol, &arguments)
                        }
                        _ => None,
                    };
                }
                self.interface_iterator_object(&name, &arguments, visited)
            }
            StaticType::Interface(name) => {
                if let Some(protocol) = self.std_iteration_protocol_name(&name) {
                    return match protocol {
                        "Iterator" | "Generator" => self.std_iteration_element(protocol, &[]),
                        _ => None,
                    };
                }
                self.interface_iterator_object(&name, &[], visited)
            }
            StaticType::Class(name) => self.class_iterator_object(&name, &[], visited),
            StaticType::GenericClass { name, arguments } => {
                self.class_iterator_object(&name, &arguments, visited)
            }
            _ => None,
        }
    }

    fn iteration_next_output_element(
        &mut self,
        output_type: usize,
        visited: &mut HashSet<usize>,
    ) -> Option<IterationElement> {
        if !visited.insert(output_type) {
            return None;
        }
        let result = self.iteration_next_output_element_inner(output_type, visited);
        visited.remove(&output_type);
        result
    }

    fn iteration_next_output_element_inner(
        &mut self,
        output_type: usize,
        visited: &mut HashSet<usize>,
    ) -> Option<IterationElement> {
        match self.types.get(output_type).cloned()? {
            StaticType::Promise { value, error } => {
                let inner = self.iteration_next_output_element(value, visited)?;
                let error_type = match inner.error_type {
                    Some(inner_error) => Some(self.intern_union([error, inner_error])),
                    None => Some(error),
                };
                Some(IterationElement {
                    element_type: inner.element_type,
                    semantics: match inner.semantics {
                        IterationSemantics::Sync => IterationSemantics::Async,
                        IterationSemantics::Async | IterationSemantics::Mixed => {
                            IterationSemantics::Mixed
                        }
                    },
                    error_type,
                })
            }
            StaticType::Union(members) => {
                let mut result = None;
                for member in members {
                    let next = self.iteration_next_output_element(member, visited)?;
                    result = Some(match result {
                        Some(previous) => self.combine_iteration_elements(previous, next),
                        None => next,
                    });
                }
                result
            }
            StaticType::GenericEnum { name, arguments } => {
                let info = self.enums.get(&name)?;
                if info.standard_name != Some("IteratorResult") {
                    return None;
                }
                Some(IterationElement {
                    element_type: arguments
                        .first()
                        .copied()
                        .unwrap_or_else(|| self.intern_type(StaticType::Unknown)),
                    semantics: IterationSemantics::Sync,
                    error_type: None,
                })
            }
            StaticType::Enum(name) => {
                let info = self.enums.get(&name)?;
                if info.standard_name == Some("IteratorResult") {
                    let transparent_type = info.transparent_types.first().cloned();
                    let element_type = transparent_type
                        .as_ref()
                        .and_then(|type_node| {
                            self.static_type_for_annotation_inner(
                                type_node,
                                &HashMap::new(),
                                &mut HashSet::new(),
                            )
                        })
                        .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                    Some(IterationElement {
                        element_type,
                        semantics: IterationSemantics::Sync,
                        error_type: None,
                    })
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn std_iteration_protocol_name(&self, name: &str) -> Option<&'static str> {
        if self.interfaces.contains_key(name) {
            return None;
        }
        matches!(name, "Iterable" | "Iterator" | "Generator").then_some(match name {
            "Iterable" => "Iterable",
            "Iterator" => "Iterator",
            "Generator" => "Generator",
            _ => unreachable!("iteration protocol name was matched above"),
        })
    }

    fn std_iteration_element(
        &mut self,
        protocol: &'static str,
        arguments: &[usize],
    ) -> Option<IterationElement> {
        if !matches!(protocol, "Iterable" | "Iterator" | "Generator") {
            return None;
        }
        if let Some(output_type) = arguments.get(2).copied() {
            return self.iteration_next_output_element(output_type, &mut HashSet::new());
        }
        Some(IterationElement {
            element_type: arguments
                .first()
                .copied()
                .unwrap_or_else(|| self.intern_type(StaticType::Unknown)),
            semantics: IterationSemantics::Sync,
            error_type: None,
        })
    }

    fn interface_iteration_source(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let key = format!(
            "interface-source:{interface_name}<{}>",
            arguments
                .iter()
                .map(|argument| self.static_type_key_for_id(*argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(key.clone()) {
            return None;
        }
        let result = self.interface_iteration_source_inner(interface_name, arguments, visited);
        visited.remove(&key);
        result
    }

    fn interface_iteration_source_inner(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let contract = self.interfaces.get(interface_name)?.clone();
        let substitutions = self.type_parameter_substitutions(&contract.type_parameters, arguments);
        if let Some(iterator_type) =
            self.interface_method_return(interface_name, &substitutions, "iterator")
        {
            if let Some(element) = self.iteration_iterator_element(iterator_type, visited) {
                return Some(element);
            }
        }
        if let Some(next_output) =
            self.interface_method_return(interface_name, &substitutions, "next")
        {
            if let Some(element) =
                self.iteration_next_output_element(next_output, &mut HashSet::new())
            {
                return Some(element);
            }
        }
        for base in &contract.base_types {
            let Some(base_type) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            if let Some(element) = self.iteration_source_element(base_type, visited) {
                return Some(element);
            }
        }
        None
    }

    fn interface_iterator_object(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let key = format!(
            "interface-iterator:{interface_name}<{}>",
            arguments
                .iter()
                .map(|argument| self.static_type_key_for_id(*argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(key.clone()) {
            return None;
        }
        let result = self.interface_iterator_object_inner(interface_name, arguments, visited);
        visited.remove(&key);
        result
    }

    fn interface_iterator_object_inner(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let contract = self.interfaces.get(interface_name)?.clone();
        let substitutions = self.type_parameter_substitutions(&contract.type_parameters, arguments);
        if let Some(next_output) =
            self.interface_method_return(interface_name, &substitutions, "next")
        {
            if let Some(element) =
                self.iteration_next_output_element(next_output, &mut HashSet::new())
            {
                return Some(element);
            }
        }
        for base in &contract.base_types {
            let Some(base_type) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            if let Some(element) = self.iteration_iterator_element(base_type, visited) {
                return Some(element);
            }
        }
        None
    }

    fn interface_method_return(
        &mut self,
        interface_name: &str,
        substitutions: &HashMap<String, usize>,
        method: &str,
    ) -> Option<usize> {
        let contract = self.interfaces.get(interface_name)?.clone();
        let contracts = contract.methods.get(method)?;
        self.callable_return_type(contracts, substitutions)
    }

    fn class_iteration_source(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let key = format!(
            "class-source:{class_name}<{}>",
            arguments
                .iter()
                .map(|argument| self.static_type_key_for_id(*argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(key.clone()) {
            return None;
        }
        let result = self.class_iteration_source_inner(class_name, arguments, visited);
        visited.remove(&key);
        result
    }

    fn class_iteration_source_inner(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let info = self.classes.get(class_name)?.clone();
        let substitutions = self.class_type_substitutions(class_name, arguments);
        if let Some(contracts) = info.instance_methods.get("iterator") {
            if let Some(return_type) = self.class_callable_return(
                contracts,
                info.instance_access.get("iterator"),
                &substitutions,
            ) {
                if let Some(element) = self.iteration_iterator_element(return_type, visited) {
                    return Some(element);
                }
            }
        }
        if let Some(contracts) = info.instance_methods.get("next") {
            if let Some(next_output) = self.class_callable_return(
                contracts,
                info.instance_access.get("next"),
                &substitutions,
            ) {
                if let Some(element) =
                    self.iteration_next_output_element(next_output, &mut HashSet::new())
                {
                    return Some(element);
                }
            }
        }
        for base in &info.bases {
            if let Some(element) = self.class_iteration_source(base, &[], visited) {
                return Some(element);
            }
        }
        None
    }

    fn class_iterator_object(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let key = format!(
            "class-iterator:{class_name}<{}>",
            arguments
                .iter()
                .map(|argument| self.static_type_key_for_id(*argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(key.clone()) {
            return None;
        }
        let result = self.class_iterator_object_inner(class_name, arguments, visited);
        visited.remove(&key);
        result
    }

    fn class_iterator_object_inner(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let info = self.classes.get(class_name)?.clone();
        let substitutions = self.class_type_substitutions(class_name, arguments);
        if let Some(contracts) = info.instance_methods.get("next") {
            if let Some(next_output) = self.class_callable_return(
                contracts,
                info.instance_access.get("next"),
                &substitutions,
            ) {
                if let Some(element) =
                    self.iteration_next_output_element(next_output, &mut HashSet::new())
                {
                    return Some(element);
                }
            }
        }
        for base in &info.bases {
            if let Some(element) = self.class_iterator_object(base, &[], visited) {
                return Some(element);
            }
        }
        None
    }

    fn callable_return_type(
        &mut self,
        contracts: &[CallableContract],
        substitutions: &HashMap<String, usize>,
    ) -> Option<usize> {
        for contract in contracts {
            if !contract.access.is_public()
                || contract.optional
                || !Self::callable_accepts_argument_count(contract, 0)
            {
                continue;
            }
            let Some(return_type) = &contract.return_type else {
                continue;
            };
            if let Some(type_id) = self.static_type_for_annotation_inner(
                return_type,
                substitutions,
                &mut HashSet::new(),
            ) {
                return Some(type_id);
            }
        }
        None
    }

    fn class_callable_return(
        &mut self,
        contracts: &[CallableContract],
        access: Option<&MemberAccess>,
        substitutions: &HashMap<String, usize>,
    ) -> Option<usize> {
        if access.is_some_and(|access| !access.is_public()) {
            return None;
        }
        self.callable_return_type(contracts, substitutions)
    }

    fn combine_iteration_elements(
        &mut self,
        left: IterationElement,
        right: IterationElement,
    ) -> IterationElement {
        let error_type = match (left.error_type, right.error_type) {
            (Some(left), Some(right)) => Some(self.intern_union([left, right])),
            (Some(error), None) | (None, Some(error)) => Some(error),
            (None, None) => None,
        };
        IterationElement {
            element_type: self.intern_union([left.element_type, right.element_type]),
            semantics: match (left.semantics, right.semantics) {
                (IterationSemantics::Sync, IterationSemantics::Sync) => IterationSemantics::Sync,
                (IterationSemantics::Async, IterationSemantics::Async) => IterationSemantics::Async,
                _ => IterationSemantics::Mixed,
            },
            error_type,
        }
    }

    fn awaited_type(&mut self, source_type: usize) -> Option<usize> {
        self.compute_awaited_standard_type(source_type, false, &mut HashSet::new())
    }

    fn compute_awaited_standard_type(
        &mut self,
        source_type: usize,
        extract_error: bool,
        expanding: &mut HashSet<usize>,
    ) -> Option<usize> {
        if !expanding.insert(source_type) {
            return Some(self.intern_type(StaticType::Unknown));
        }
        let result =
            self.compute_awaited_standard_type_inner(source_type, extract_error, expanding);
        expanding.remove(&source_type);
        result
    }

    fn compute_awaited_standard_type_inner(
        &mut self,
        source_type: usize,
        extract_error: bool,
        expanding: &mut HashSet<usize>,
    ) -> Option<usize> {
        match self.types.get(source_type).cloned()? {
            StaticType::Promise { value, error } => {
                if extract_error {
                    let nested = self.compute_awaited_standard_type(value, true, expanding)?;
                    Some(self.intern_union([error, nested]))
                } else {
                    self.compute_awaited_standard_type(value, false, expanding)
                }
            }
            StaticType::Union(members) => {
                let results = members
                    .into_iter()
                    .map(|member| {
                        self.compute_awaited_standard_type(member, extract_error, expanding)
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(self.intern_union(results))
            }
            StaticType::GenericEnum { name, arguments } => {
                if let Some(members) = self.transparent_enum_member_types(&name, &arguments) {
                    let results = members
                        .into_iter()
                        .map(|member| {
                            self.compute_awaited_standard_type(member, extract_error, expanding)
                        })
                        .collect::<Option<Vec<_>>>()?;
                    Some(self.intern_union(results))
                } else if extract_error {
                    Some(self.intern_type(StaticType::Never))
                } else {
                    Some(source_type)
                }
            }
            StaticType::Enum(name) => {
                if let Some(members) = self.transparent_enum_member_types(&name, &[]) {
                    let results = members
                        .into_iter()
                        .map(|member| {
                            self.compute_awaited_standard_type(member, extract_error, expanding)
                        })
                        .collect::<Option<Vec<_>>>()?;
                    Some(self.intern_union(results))
                } else if extract_error {
                    Some(self.intern_type(StaticType::Never))
                } else {
                    Some(source_type)
                }
            }
            StaticType::Unknown => Some(source_type),
            _ if extract_error => Some(self.intern_type(StaticType::Never)),
            _ => Some(source_type),
        }
    }

    fn transparent_enum_member_types(
        &mut self,
        enum_name: &str,
        arguments: &[usize],
    ) -> Option<Vec<usize>> {
        let info = self.enums.get(enum_name)?.clone();
        if info.transparent_types.is_empty() {
            return None;
        }
        let substitutions = info
            .type_parameter_names
            .iter()
            .zip(arguments)
            .map(|(parameter, argument)| (parameter.clone(), *argument))
            .collect::<HashMap<_, _>>();
        info.transparent_types
            .iter()
            .map(|type_node| {
                self.static_type_for_annotation_inner(
                    type_node,
                    &substitutions,
                    &mut HashSet::new(),
                )
            })
            .collect()
    }

    fn promise_error_type(&self, type_id: usize) -> Option<usize> {
        match self.types.get(type_id)? {
            StaticType::Promise { error, .. } => Some(*error),
            _ => None,
        }
    }

    fn begin_promise_effects(&mut self, annotated: Option<usize>, span: Span, track: bool) -> bool {
        if !track {
            return false;
        }
        let declared_error = annotated.and_then(|type_id| self.promise_error_type(type_id));
        self.promise_effects.push(PromiseEffectFrame {
            span,
            declared_error,
            inferred_errors: Vec::new(),
            caught_errors: Vec::new(),
            pending_release_errors: Vec::new(),
            caught_release_errors: Vec::new(),
        });
        true
    }

    fn finish_promise_effects(&mut self) -> Option<usize> {
        let frame = self.promise_effects.pop()?;
        let mut errors = frame.inferred_errors;
        errors.extend(frame.caught_errors);
        for release_error in frame.pending_release_errors {
            errors = self.merge_rejection_errors(errors, release_error);
        }
        let mut seen = HashSet::new();
        let errors = errors
            .into_iter()
            .filter(|error| {
                seen.insert(*error)
                    && !matches!(
                        self.types.get(*error),
                        Some(StaticType::Never | StaticType::Unknown)
                    )
            })
            .collect::<Vec<_>>();
        if errors.is_empty() {
            return None;
        }
        let inferred_error = self.intern_union(errors);
        let Some(declared_error) = frame.declared_error else {
            return Some(inferred_error);
        };
        if self.is_suppressed_error_widening(declared_error, inferred_error) {
            return None;
        }
        if self.static_types_compatible(declared_error, inferred_error) {
            return None;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            frame.span,
            "promise-error-mismatch",
            format!(
                "declared rejection type `{}` does not cover inferred rejection type `{}`",
                self.display_static_type(declared_error),
                self.display_static_type(inferred_error)
            ),
        ));
        None
    }

    fn merge_inferred_promise_errors(
        &mut self,
        inferred_return: usize,
        inferred_errors: Option<usize>,
    ) -> usize {
        if !matches!(
            self.types.get(inferred_return),
            Some(StaticType::Promise { .. })
        ) {
            return inferred_return;
        }
        let value = self
            .compute_awaited_standard_type(inferred_return, false, &mut HashSet::new())
            .unwrap_or(inferred_return);
        let inferred_return_errors = self
            .compute_awaited_standard_type(inferred_return, true, &mut HashSet::new())
            .unwrap_or_else(|| self.intern_type(StaticType::Never));
        let mut errors = Vec::new();
        let mut seen = HashSet::new();
        self.collect_promise_error_members(inferred_return_errors, &mut errors, &mut seen);
        if let Some(inferred_error) = inferred_errors {
            self.collect_promise_error_members(inferred_error, &mut errors, &mut seen);
        }
        let error = if errors.is_empty() {
            self.intern_type(StaticType::Never)
        } else {
            self.intern_union(errors)
        };
        self.intern_type(StaticType::Promise { value, error })
    }

    fn collect_promise_error_members(
        &self,
        type_id: usize,
        members: &mut Vec<usize>,
        seen: &mut HashSet<usize>,
    ) {
        match self.types.get(type_id) {
            Some(StaticType::Union(nested)) => {
                for nested in nested {
                    self.collect_promise_error_members(*nested, members, seen);
                }
            }
            Some(StaticType::Never | StaticType::Unknown) | None => {}
            Some(_) if seen.insert(type_id) => members.push(type_id),
            Some(_) => {}
        }
    }

    fn record_promise_errors(&mut self, type_id: usize, awaited: bool) {
        let mut pending = vec![type_id];
        let mut errors = Vec::new();
        let mut seen = HashSet::new();
        while let Some(type_id) = pending.pop() {
            match self.types.get(type_id) {
                Some(StaticType::Promise { error, .. })
                    if !matches!(
                        self.types.get(*error),
                        Some(StaticType::Never | StaticType::Unknown)
                    ) =>
                {
                    if seen.insert(*error) {
                        errors.push(*error);
                    }
                    if let Some(StaticType::Promise { value, .. }) = self.types.get(type_id) {
                        pending.push(*value);
                    }
                }
                Some(StaticType::Promise { value, .. }) => pending.push(*value),
                Some(StaticType::Union(members)) => pending.extend(members.iter().copied()),
                _ => {}
            }
        }
        if awaited && !errors.is_empty() {
            let depth = self.context().catch_depth.min(self.catch_scopes.len());
            let start = self.catch_scopes.len().saturating_sub(depth);
            let mut uncaught = Vec::new();
            for error in errors {
                let mut caught = false;
                for index in (start..self.catch_scopes.len()).rev() {
                    self.catch_scopes[index].seen_errors.push(error);
                    let handled = self.catch_scopes[index].handlers.iter().any(|handler| {
                        handler.catch_all
                            || handler
                                .types
                                .iter()
                                .any(|pattern| self.static_types_compatible(*pattern, error))
                    });
                    if handled {
                        caught = true;
                        break;
                    }
                }
                if !caught {
                    uncaught.push(error);
                }
            }
            errors = uncaught;
        }
        if let Some(frame) = self.promise_effects.last_mut() {
            frame.caught_errors.extend(errors);
        }
    }

    fn record_unknown_promise_error(&mut self) {
        let depth = self.context().catch_depth.min(self.catch_scopes.len());
        let start = self.catch_scopes.len().saturating_sub(depth);
        for scope in &mut self.catch_scopes[start..] {
            scope.unknown_errors = true;
        }
    }

    fn record_await_using_release_error(&mut self, error: usize) {
        let value = self.intern_type(StaticType::Void);
        let promise = self.intern_type(StaticType::Promise { value, error });
        let depth = self.context().catch_depth.min(self.catch_scopes.len());
        let start = self.catch_scopes.len().saturating_sub(depth);
        for index in start..self.catch_scopes.len() {
            self.catch_scopes[index].seen_errors.push(error);
        }
        self.record_promise_errors(promise, true);
        let merged = {
            let pending = self
                .promise_effects
                .last_mut()
                .map(|frame| std::mem::take(&mut frame.pending_release_errors));
            pending.map(|pending| self.merge_rejection_errors(pending, error))
        };
        if let (Some(merged), Some(frame)) = (merged, self.promise_effects.last_mut()) {
            frame.pending_release_errors = merged;
        }
    }

    fn merge_rejection_errors(&mut self, errors: Vec<usize>, release_error: usize) -> Vec<usize> {
        if errors.is_empty() || errors == vec![release_error] {
            return vec![release_error];
        }
        if errors.contains(&release_error) {
            return errors;
        }
        let error_base = self.error_base_type();
        let suppressed = error_base;
        let error = error_base;
        let suppressed_type = self.generic_class_type(
            stdlib::export_by_name("SuppressedError")
                .map_or("SuppressedError", |export| export.name),
            [error, suppressed],
        );
        if self.is_std_class_type(suppressed_type, "SuppressedError") {
            vec![suppressed_type]
        } else {
            vec![error_base]
        }
    }

    fn error_base_type(&mut self) -> usize {
        self.annotation_type_from_std("Error")
            .unwrap_or_else(|| self.intern_type(StaticType::Class("Error".to_owned())))
    }

    fn is_std_class_type(&self, type_id: usize, name: &str) -> bool {
        match self.types.get(type_id) {
            Some(StaticType::Class(actual) | StaticType::Interface(actual))
            | Some(StaticType::GenericClass { name: actual, .. })
            | Some(StaticType::GenericInterface { name: actual, .. }) => {
                stdlib::export_by_name(actual).is_some_and(|export| export.name == name)
            }
            _ => false,
        }
    }

    fn is_suppressed_error_widening(&self, declared: usize, inferred: usize) -> bool {
        let declared = match self.types.get(declared) {
            Some(StaticType::GenericClass { name, arguments })
                if stdlib::export_by_name(name)
                    .is_some_and(|export| export.name == "SuppressedError")
                    && arguments.len() == 2 =>
            {
                arguments
            }
            _ => return false,
        };
        let members = match self.types.get(inferred) {
            Some(StaticType::Union(members)) => members.clone(),
            None | Some(StaticType::Never | StaticType::Unknown) => return false,
            Some(_) => vec![inferred],
        };
        let is_error_member = |type_id: usize| {
            matches!(self.types.get(type_id), Some(StaticType::Class(name) | StaticType::GenericClass { name, .. }) if self.class_derives_from(name, "Error"))
                || stdlib::export_by_name(match self.types.get(type_id) {
                    Some(StaticType::Class(name)) => name.as_str(),
                    Some(StaticType::GenericClass { name, .. }) => name.as_str(),
                    _ => return false,
                })
                .is_some_and(|export| export.name == "Error")
        };
        declared.iter().all(|argument| is_error_member(*argument))
            && members.iter().all(|member| is_error_member(*member))
    }

    fn annotation_type_from_std(&mut self, name: &str) -> Option<usize> {
        let type_node = TypeNode {
            span: Span::new(0, 0),
            kind: TypeNodeKind::Named {
                name: Identifier {
                    span: Span::new(0, 0),
                    name: name.to_owned(),
                },
                arguments: Vec::new(),
            },
        };
        let type_id = self.static_type_for_annotation(&type_node)?;
        match self.types.get(type_id) {
            Some(StaticType::Class(actual) | StaticType::Interface(actual))
                if stdlib::export_by_name(actual).is_some_and(|export| export.name == name) =>
            {
                Some(type_id)
            }
            Some(
                StaticType::GenericClass { name: actual, .. }
                | StaticType::GenericInterface { name: actual, .. },
            ) if stdlib::export_by_name(actual).is_some_and(|export| export.name == name) => {
                Some(type_id)
            }
            _ => None,
        }
    }

    fn generic_class_type(
        &mut self,
        name: impl Into<String>,
        arguments: impl IntoIterator<Item = usize>,
    ) -> usize {
        let name = name.into();
        let arguments = arguments.into_iter().collect::<Vec<_>>();
        if arguments.is_empty() {
            return self.intern_type(StaticType::Class(name));
        }
        self.intern_type(StaticType::GenericClass { name, arguments })
    }

    fn standard_generic_interface_type(
        &mut self,
        name: &str,
        arguments: impl IntoIterator<Item = usize>,
    ) -> Option<usize> {
        let export = stdlib::export_by_name(name)?;
        let canonical = export.name;
        let arguments = arguments.into_iter().collect::<Vec<_>>();
        Some(self.intern_type(StaticType::GenericInterface {
            name: canonical.to_owned(),
            arguments,
        }))
    }

    fn canonical_type_name(&self, name: &str) -> Option<&str> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.types.get(name))
            .or_else(|| self.qualified_types.get(name))
            .and_then(|binding| binding.canonical.as_deref())
    }

    fn canonical_type_node_name(&self, type_node: &TypeNode) -> Option<String> {
        let name = type_node_type_name(type_node)?;
        Some(self.canonical_type_name(&name).unwrap_or(&name).to_owned())
    }

    fn resolve_loop_body(&mut self, body: &Statement) {
        let context = self.context();
        self.push_context(Context {
            break_allowed: true,
            continue_allowed: true,
            ..context
        });
        self.resolve_statement(body, false);
        self.pop_context();
    }

    fn resolve_try(&mut self, try_statement: &TryStatement) {
        let (seen_errors, unknown_errors) = if try_statement.catch_clauses.is_empty() {
            self.resolve_block(&try_statement.body);
            (Vec::new(), false)
        } else {
            let catch_scope = self.catch_scope_for_clauses(&try_statement.catch_clauses);
            let context = self.context();
            self.push_context(Context {
                catch_depth: context.catch_depth + 1,
                ..context
            });
            self.catch_scopes.push(catch_scope);
            self.resolve_block(&try_statement.body);
            let scope = self.catch_scopes.pop().unwrap_or_default();
            self.pop_context();
            (scope.seen_errors, scope.unknown_errors)
        };
        if let Some(first_catch) = try_statement.catch_clauses.first() {
            if seen_errors.is_empty() && !unknown_errors {
                self.diagnostics.push(Diagnostic::error_with_code(
                    first_catch.span,
                    "catch-without-rejection",
                    "`catch` requires a possible Promise rejection in the `try` block; use `finally` when no rejection can occur",
                ));
            }
        }
        let mut remaining_errors = seen_errors.clone();

        for (index, catch_clause) in try_statement.catch_clauses.iter().enumerate() {
            if catch_clause.parameter.is_none() && index + 1 != try_statement.catch_clauses.len() {
                self.diagnostics.push(Diagnostic::error(
                    catch_clause.span,
                    "a catch-all clause must be the last catch clause",
                ));
            }

            let mut type_nodes = Vec::new();
            let catch_all = catch_clause.parameter.as_ref().is_none_or(|parameter| {
                let mut catch_all = parameter.type_node.is_none();
                if let Some(type_node) = &parameter.type_node {
                    type_nodes.push(type_node.clone());
                    catch_all = false;
                }
                if let Some(pattern) = &parameter.pattern {
                    catch_all &= collect_catch_pattern_type_nodes(pattern, &mut type_nodes);
                }
                catch_all
            });
            let matched_errors = if catch_all {
                remaining_errors.clone()
            } else {
                let pattern_types = type_nodes
                    .iter()
                    .filter_map(|type_node| self.static_type_for_annotation(type_node))
                    .collect::<Vec<_>>();
                remaining_errors
                    .iter()
                    .copied()
                    .filter(|error| {
                        pattern_types
                            .iter()
                            .any(|pattern| self.static_types_compatible(*pattern, *error))
                    })
                    .collect::<Vec<_>>()
            };
            let inferred_catch_error = self.inferred_catch_error_type(&matched_errors);
            let remove_caught_errors = self
                .promise_effects
                .last()
                .map(|frame| {
                    frame
                        .inferred_errors
                        .iter()
                        .filter(|error| matched_errors.contains(error))
                        .copied()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if let Some(frame) = self.promise_effects.last_mut() {
                frame
                    .inferred_errors
                    .retain(|error| !remove_caught_errors.contains(error));
                frame.caught_errors.extend(remove_caught_errors);
            }

            self.push_scope();
            if let Some(parameter) = &catch_clause.parameter {
                if let Some(pattern) = &parameter.pattern {
                    self.resolve_pattern_types(pattern);
                    self.declare_catch_pattern(pattern);
                    self.apply_catch_pattern_types(pattern, inferred_catch_error);
                } else if !parameter.name.name.is_empty() {
                    self.declare(&parameter.name, BindingKind::Const, true);
                    self.set_binding_type(&parameter.name.name, inferred_catch_error);
                }
                if let Some(type_node) = &parameter.type_node {
                    self.resolve_type_node(type_node);
                    let type_id = self.static_type_for_annotation(type_node);
                    self.set_binding_type(&parameter.name.name, type_id);
                }
                if let Some(guard) = &parameter.guard {
                    self.resolve_expression(guard);
                }
                if parameter.guard.is_none() {
                    if catch_all {
                        remaining_errors.clear();
                    } else {
                        remaining_errors.retain(|error| !matched_errors.contains(error));
                    }
                }
            }
            self.resolve_block(&catch_clause.body);
            self.pop_scope();

            let caught_release_errors = self
                .promise_effects
                .last()
                .map(|frame| {
                    frame
                        .pending_release_errors
                        .iter()
                        .filter(|error| matched_errors.contains(error))
                        .copied()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let already_caught = self
                .promise_effects
                .last()
                .map(|frame| frame.caught_release_errors.clone())
                .unwrap_or_default();
            let newly_caught = caught_release_errors
                .into_iter()
                .filter(|error| !already_caught.contains(error))
                .collect::<Vec<_>>();
            if let Some(frame) = self.promise_effects.last_mut() {
                frame
                    .pending_release_errors
                    .retain(|error| !newly_caught.contains(error));
                frame.caught_release_errors.extend(newly_caught);
            }
        }

        if let Some(finally_body) = &try_statement.finally_body {
            self.resolve_block(finally_body);
        }
    }

    fn catch_scope_for_clauses(&mut self, clauses: &[CatchClause]) -> CatchScope {
        let mut handlers = Vec::new();
        for clause in clauses {
            let Some(parameter) = &clause.parameter else {
                handlers.push(CatchHandler {
                    catch_all: true,
                    types: Vec::new(),
                });
                continue;
            };
            if parameter.guard.is_some() {
                continue;
            }
            let mut type_nodes = Vec::new();
            let mut catch_all = parameter.type_node.is_none();
            if let Some(type_node) = &parameter.type_node {
                type_nodes.push(type_node.clone());
            }
            if let Some(pattern) = &parameter.pattern {
                catch_all &= collect_catch_pattern_type_nodes(pattern, &mut type_nodes);
            }
            let types = type_nodes
                .iter()
                .filter_map(|type_node| self.static_type_for_annotation(type_node))
                .collect::<Vec<_>>();
            handlers.push(CatchHandler { catch_all, types });
        }
        CatchScope {
            handlers,
            seen_errors: Vec::new(),
            unknown_errors: false,
        }
    }

    fn inferred_catch_error_type(&mut self, errors: &[usize]) -> Option<usize> {
        let mut seen = HashSet::new();
        let errors = errors
            .iter()
            .copied()
            .filter(|error| {
                seen.insert(*error)
                    && !matches!(
                        self.types.get(*error),
                        Some(StaticType::Never | StaticType::Unknown)
                    )
            })
            .collect::<Vec<_>>();
        (!errors.is_empty()).then(|| self.intern_union(errors))
    }

    fn apply_catch_pattern_types(&mut self, pattern: &Pattern, inferred_error: Option<usize>) {
        match &pattern.kind {
            PatternKind::Binding(identifier) => {
                self.set_binding_type(&identifier.name, inferred_error);
            }
            PatternKind::Type {
                type_node,
                binding: Some(identifier),
                ..
            } => {
                let type_id = self.static_type_for_annotation(type_node);
                self.set_binding_type(&identifier.name, type_id);
            }
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.apply_catch_pattern_types(alternative, inferred_error);
                }
            }
            _ => {}
        }
    }

    fn declare_catch_pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Binding(identifier)
            | PatternKind::Type {
                binding: Some(identifier),
                ..
            } => self.declare_catch_binding(identifier),
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.declare_catch_pattern(alternative);
                }
            }
            _ => {}
        }
    }

    fn declare_catch_binding(&mut self, identifier: &Identifier) {
        if !self.current_scope_contains(&identifier.name) {
            self.declare(identifier, BindingKind::Const, true);
        }
    }

    fn declare_match_pattern_bindings(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Binding(identifier)
            | PatternKind::Type {
                binding: Some(identifier),
                ..
            } => {
                if !self.current_scope_contains(&identifier.name) {
                    self.declare(identifier, BindingKind::Const, true);
                }
            }
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.declare_match_pattern_bindings(alternative);
                }
            }
            PatternKind::Array(array) => {
                for element in &array.elements {
                    self.declare_match_pattern_bindings(element);
                }
            }
            PatternKind::Enum { payload, .. } => {
                if let Some(payload) = payload {
                    for element in payload {
                        self.declare_match_pattern_bindings(element);
                    }
                }
            }
            PatternKind::Rest(inner) => self.declare_match_pattern_bindings(inner),
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Literal(_)
            | PatternKind::SpecialConstant(_)
            | PatternKind::Type { binding: None, .. } => {}
        }
    }

    fn narrow_match_subject_type(
        &mut self,
        subject_type: Option<usize>,
        pattern: &Pattern,
    ) -> Option<usize> {
        match &pattern.kind {
            PatternKind::Type { type_node, .. } => {
                let pattern_type = self.static_type_for_annotation(type_node);
                self.narrow_to_pattern_type(subject_type, pattern_type)
            }
            PatternKind::Or(alternatives) => {
                let narrowed = alternatives
                    .iter()
                    .filter_map(|alternative| {
                        self.narrow_match_subject_type(subject_type, alternative)
                    })
                    .collect::<Vec<_>>();
                if narrowed.is_empty() {
                    subject_type
                } else {
                    Some(self.intern_union(narrowed))
                }
            }
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Binding(_)
            | PatternKind::Literal(_)
            | PatternKind::SpecialConstant(_)
            | PatternKind::Array(_)
            | PatternKind::Enum { .. }
            | PatternKind::Rest(_) => subject_type,
        }
    }

    fn narrow_to_pattern_type(
        &mut self,
        subject_type: Option<usize>,
        pattern_type: Option<usize>,
    ) -> Option<usize> {
        let Some(pattern_type) = pattern_type else {
            return subject_type;
        };
        let Some(subject_type) = subject_type else {
            return Some(pattern_type);
        };
        match self.types.get(subject_type).cloned() {
            Some(StaticType::Unknown) => Some(pattern_type),
            Some(StaticType::Union(members)) => {
                let narrowed = members
                    .into_iter()
                    .filter(|member| self.static_types_compatible(pattern_type, *member))
                    .collect::<Vec<_>>();
                Some(self.intern_union(narrowed))
            }
            _ if self.static_types_compatible(pattern_type, subject_type) => Some(subject_type),
            _ => Some(pattern_type),
        }
    }

    fn apply_match_pattern_types(&mut self, pattern: &Pattern, subject_type: Option<usize>) {
        match &pattern.kind {
            PatternKind::Binding(identifier) => {
                self.set_binding_type(&identifier.name, subject_type);
            }
            PatternKind::Type {
                binding: Some(identifier),
                type_node,
            } => {
                let pattern_type = self.static_type_for_annotation(type_node);
                let binding_type = self.narrow_to_pattern_type(subject_type, pattern_type);
                self.set_binding_type(&identifier.name, binding_type.or(pattern_type));
            }
            PatternKind::Type { binding: None, .. }
            | PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Literal(_)
            | PatternKind::SpecialConstant(_) => {}
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.apply_match_pattern_types(alternative, subject_type);
                }
                let binding_types = alternatives
                    .iter()
                    .map(|alternative| match_pattern_binding_types(self, alternative, subject_type))
                    .collect::<Vec<_>>();
                let names = match_pattern_binding_names(pattern);
                for name in names {
                    let types = binding_types
                        .iter()
                        .filter_map(|bindings| bindings.get(name).copied())
                        .collect::<Vec<_>>();
                    if types.is_empty() {
                        continue;
                    }
                    if let Some(common) = self.common_type_for_values(&types) {
                        self.set_binding_type(name, Some(common));
                    } else {
                        self.set_binding_type(name, None);
                        self.diagnostics.push(Diagnostic::error_with_code(
                            alternative_span(alternatives),
                            "pattern-binding-type",
                            format!(
                                "multi-pattern binding `{name}` has no unique common type; add an explicit type annotation"
                            ),
                        ));
                    }
                }
            }
            PatternKind::Array(array) => {
                let tuple_elements =
                    match subject_type.and_then(|type_id| self.types.get(type_id).cloned()) {
                        Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                            Some(elements)
                        }
                        _ => None,
                    };
                let array_element =
                    match subject_type.and_then(|type_id| self.types.get(type_id).cloned()) {
                        Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                            Some(element)
                        }
                        _ => None,
                    };
                let mut index = 0usize;
                for element in &array.elements {
                    if matches!(element.kind, PatternKind::Rest(_)) {
                        let rest_type = tuple_elements.as_ref().map(|elements| {
                            self.intern_type(StaticType::Tuple(
                                elements.get(index..).unwrap_or_default().to_vec(),
                            ))
                        });
                        self.apply_match_pattern_types(element, rest_type.or(array_element));
                    } else {
                        let element_type = tuple_elements
                            .as_ref()
                            .and_then(|elements| elements.get(index).copied())
                            .or(array_element);
                        self.apply_match_pattern_types(element, element_type);
                        index += 1;
                    }
                }
            }
            PatternKind::Enum {
                name,
                member,
                payload,
            } => {
                if let Some(payload) = payload {
                    let payload_fields = self
                        .enum_key_for_entity_name(name)
                        .and_then(|enum_name| self.enums.get(&enum_name).cloned())
                        .and_then(|info| {
                            info.payload_fields
                                .get(&member.name)
                                .cloned()
                                .map(|fields| (fields, info.type_parameters))
                        });
                    for (index, element) in payload.iter().enumerate() {
                        let field_type =
                            payload_fields.as_ref().and_then(|(fields, parameters)| {
                                let field = fields.get(index)?;
                                if type_node_has_unresolved_parameter(
                                    field,
                                    parameters,
                                    &HashMap::new(),
                                ) {
                                    None
                                } else {
                                    self.static_type_for_annotation(field)
                                }
                            });
                        self.apply_match_pattern_types(element, field_type);
                    }
                }
            }
            PatternKind::Rest(inner) => {
                self.apply_match_pattern_types(inner, subject_type);
            }
        }
    }

    fn resolve_block(&mut self, block: &BlockStatement) {
        self.push_scope();
        self.predeclare_scope_bindings(&block.statements);
        for statement in &block.statements {
            self.resolve_statement(statement, false);
        }
        self.pop_scope();
    }

    fn resolve_match_arm_block(&mut self, block: &BlockStatement) -> MatchValueInfo {
        self.push_scope();
        self.predeclare_scope_bindings(&block.statements);
        for statement in &block.statements {
            self.resolve_statement(statement, false);
        }
        let info = self.match_block_value_info(&block.statements);
        self.pop_scope();
        info
    }

    fn resolve_function(&mut self, function: &FunctionDeclaration) {
        let inferred_return = self.resolve_callable(
            &function.type_parameters,
            &function.parameters,
            function.return_type.as_ref(),
            &function.body.statements,
            false,
            function.is_async,
            function.is_generator,
        );
        if let Some(inferred_return) = inferred_return {
            self.set_function_inferred_return(&function.name.name, function.span, inferred_return);
        }
        self.check_return_paths(
            function.span,
            function.return_type.as_ref(),
            &function.body.statements,
            function.is_async,
            function.is_generator,
            false,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_callable(
        &mut self,
        type_parameters: &[TypeParameter],
        parameters: &[Parameter],
        return_type: Option<&TypeNode>,
        body: &[Statement],
        this_allowed: bool,
        await_allowed: bool,
        is_generator: bool,
    ) -> Option<usize> {
        let return_value_required =
            !is_generator && return_type_requires_value(return_type, await_allowed);
        let annotated_return_type =
            return_type.and_then(|type_node| self.static_type_for_annotation(type_node));
        let generator_yield = if is_generator {
            annotated_return_type.and_then(|return_type| self.generator_yield_type(return_type))
        } else {
            None
        };
        let mut return_type_id = annotated_return_type;
        let mut return_promise_type = None;
        if await_allowed && !is_generator {
            if let Some(annotated) = annotated_return_type {
                if let Some(StaticType::Promise { value, .. }) = self.types.get(annotated) {
                    return_type_id = Some(*value);
                    return_promise_type = Some(annotated);
                }
            }
        }
        let effect_span = return_type
            .map(|type_node| type_node.span)
            .or_else(|| parameters.first().map(|parameter| parameter.span))
            .unwrap_or_else(|| Span::new(0, 0));
        let tracks_promise_effects = self.begin_promise_effects(
            annotated_return_type,
            effect_span,
            await_allowed && !is_generator,
        );
        self.push_context(Context {
            returns_allowed: true,
            return_value_required,
            return_type: return_type_id,
            return_promise_type,
            generator_yield,
            await_allowed,
            this_allowed,
            super_allowed: this_allowed,
            break_allowed: false,
            continue_allowed: false,
            catch_depth: 0,
        });
        self.push_function_scope();
        self.resolve_type_parameters(type_parameters);
        self.resolve_parameters(parameters, None);
        if let Some(return_type) = return_type {
            self.resolve_type_node(return_type);
        }
        self.predeclare_scope_bindings(body);
        for statement in body {
            self.resolve_statement(statement, false);
        }
        let inferred_return = if return_type.is_none() && !is_generator {
            self.infer_callable_return_type(effect_span, body, false, await_allowed)
        } else {
            None
        };
        let inferred_errors = if tracks_promise_effects {
            self.finish_promise_effects()
        } else {
            None
        };
        let inferred_return = inferred_return.map(|inferred_return| {
            self.merge_inferred_promise_errors(inferred_return, inferred_errors)
        });
        self.pop_scope();
        self.pop_context();
        if is_generator {
            self.infer_generator_return_type(effect_span, body)
        } else {
            inferred_return
        }
    }

    fn set_function_inferred_return(&mut self, name: &str, span: Span, inferred: usize) {
        for scope in self.scopes.iter_mut().rev() {
            let Some(contracts) = scope.function_contracts.get_mut(name) else {
                continue;
            };
            let mut updated = false;
            for contract in contracts {
                if contract.span == span {
                    contract.inferred_return_type = Some(inferred);
                    updated = true;
                }
            }
            if updated {
                return;
            }
        }
    }

    fn set_method_inferred_return(
        &mut self,
        owner: &str,
        name: &str,
        is_static: bool,
        span: Span,
        inferred: usize,
    ) {
        if let Some(info) = self.classes.get_mut(owner) {
            let methods = if is_static {
                &mut info.static_methods
            } else {
                &mut info.instance_methods
            };
            if let Some(contracts) = methods.get_mut(name) {
                update_callable_return_type(contracts, span, inferred);
            }
        }
        if !is_static {
            if let Some(contract) = self.interfaces.get_mut(owner) {
                if let Some(contracts) = contract.methods.get_mut(name) {
                    update_callable_return_type(contracts, span, inferred);
                }
                if let Some(contracts) = contract.default_methods.get_mut(name) {
                    update_callable_return_type(contracts, span, inferred);
                }
            }
        }
    }

    fn infer_callable_return_type(
        &mut self,
        span: Span,
        body: &[Statement],
        implicit_tail: bool,
        is_async: bool,
    ) -> Option<usize> {
        let flow = block_flow(body, implicit_tail);
        let mut collected = CollectedReturnValues::default();
        collect_return_values(body, implicit_tail, &mut collected);

        let mut values = Vec::new();
        for expression in collected.values {
            let Some(type_id) = self.static_type_for_expression(expression) else {
                if self.reported_expression_errors.insert((
                    span.start,
                    span.end,
                    "return-type-inference",
                )) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "return-type-inference",
                        "cannot infer a unique function return type; add an explicit return type annotation",
                    ));
                }
                return None;
            };
            values.push(type_id);
        }

        let has_void_path = collected.bare_return || flow != BlockFlow::Returns;
        let success_type = if values.is_empty() {
            if has_void_path {
                self.intern_type(StaticType::Void)
            } else {
                self.intern_type(StaticType::Never)
            }
        } else if has_void_path {
            if self.reported_expression_errors.insert((
                span.start,
                span.end,
                "return-type-inference",
            )) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "return-type-inference",
                    "some return paths produce a value while others complete without one; add an explicit return type annotation",
                ));
            }
            return None;
        } else {
            let Some(common) = self.common_type_for_values(&values) else {
                let displayed = values
                    .iter()
                    .map(|value| self.display_static_type(*value))
                    .collect::<Vec<_>>()
                    .join(", ");
                if self.reported_expression_errors.insert((
                    span.start,
                    span.end,
                    "return-type-inference",
                )) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "return-type-inference",
                        format!(
                            "return values have no unique common type ({displayed}); add an explicit return type annotation"
                        ),
                    ));
                }
                return None;
            };
            common
        };

        if is_async {
            let error = self.intern_type(StaticType::Never);
            Some(self.intern_type(StaticType::Promise {
                value: success_type,
                error,
            }))
        } else {
            Some(success_type)
        }
    }

    fn infer_generator_return_type(&mut self, span: Span, body: &[Statement]) -> Option<usize> {
        let mut values = Vec::new();
        collect_yield_values(body, &mut values);
        let mut yielded = Vec::new();
        for expression in values {
            let Some(type_id) = self.static_type_for_expression(expression) else {
                if self.reported_expression_errors.insert((
                    span.start,
                    span.end,
                    "return-type-inference",
                )) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "return-type-inference",
                        "cannot infer a unique generator yield type; add an explicit return type annotation",
                    ));
                }
                return None;
            };
            yielded.push(type_id);
        }
        let element = if yielded.is_empty() {
            self.intern_type(StaticType::Never)
        } else {
            let Some(common) = self.common_type_for_values(&yielded) else {
                let displayed = yielded
                    .iter()
                    .map(|value| self.display_static_type(*value))
                    .collect::<Vec<_>>()
                    .join(", ");
                if self.reported_expression_errors.insert((
                    span.start,
                    span.end,
                    "return-type-inference",
                )) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "return-type-inference",
                        format!(
                            "yield values have no unique common type ({displayed}); add an explicit return type annotation"
                        ),
                    ));
                }
                return None;
            };
            common
        };
        self.standard_generic_interface_type("Generator", [element])
    }

    fn generator_yield_type(&mut self, return_type: usize) -> Option<usize> {
        let canonical = stdlib::export_by_name("Generator").map(|export| export.name)?;
        match self.types.get(return_type).cloned()? {
            StaticType::GenericInterface { name, arguments } if name == canonical => {
                arguments.first().copied()
            }
            StaticType::GenericClass { name, arguments } if name == canonical => {
                arguments.first().copied()
            }
            _ => None,
        }
    }

    fn check_return_paths(
        &mut self,
        span: Span,
        return_type: Option<&TypeNode>,
        body: &[Statement],
        is_async: bool,
        is_generator: bool,
        implicit_tail: bool,
    ) {
        if is_generator || !return_type_requires_value(return_type, is_async) {
            return;
        }
        if block_flow(body, implicit_tail) == BlockFlow::FallsThrough {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "missing-return",
                "not all code paths return a value required by the declared return type",
            ));
        }
    }

    fn resolve_parameters(
        &mut self,
        parameters: &[Parameter],
        contextual: Option<&[StaticFunctionParameter]>,
    ) {
        let mut optional_seen = false;

        for (index, parameter) in parameters.iter().enumerate() {
            if parameter.is_rest && index + 1 != parameters.len() {
                self.diagnostics.push(Diagnostic::error(
                    parameter.span,
                    "a rest parameter must be the last parameter",
                ));
            }

            if optional_seen && !parameter.optional && !parameter.is_rest {
                self.diagnostics.push(Diagnostic::error(
                    parameter.span,
                    "a required parameter cannot follow an optional parameter",
                ));
            }
            optional_seen |= parameter.optional;

            self.declare_binding_pattern(&parameter.pattern, BindingKind::Parameter, true);
            if let Some(type_node) = &parameter.type_node {
                self.resolve_type_node(type_node);
                let type_id = self.static_type_for_annotation(type_node).map(|type_id| {
                    if parameter.optional {
                        let undefined = self.intern_type(StaticType::Undefined);
                        self.intern_union([type_id, undefined])
                    } else {
                        type_id
                    }
                });
                if let Some(identifier) = parameter.pattern.as_identifier() {
                    self.set_binding_type(&identifier.name, type_id);
                    if type_id.is_none() && !parameter.optional {
                        self.record_unresolved_value_type(identifier, type_node);
                    }
                }
            } else if let Some(type_id) = contextual.and_then(|parameters| parameters.get(index)) {
                if let Some(identifier) = parameter.pattern.as_identifier() {
                    self.set_binding_type(&identifier.name, Some(type_id.type_id));
                }
            }
            if let Some(default_value) = &parameter.default_value {
                self.resolve_expression(default_value);
            }
            self.resolve_binding_pattern_defaults(&parameter.pattern);
        }
    }

    fn resolve_class(&mut self, class: &ClassDeclaration) {
        let canonical = self.declaration_canonical_name(&class.name.name);
        self.register_class(
            &canonical,
            class.is_abstract,
            class.extends.as_ref(),
            &class.type_parameters,
            &class.implements,
            &class.members,
        );
        self.check_member_overrides(&canonical, &class.members);
        self.push_scope();
        self.resolve_type_parameters(&class.type_parameters);
        self.resolve_class_heritage(class.extends.as_ref(), &class.implements);
        self.resolve_class_members(&canonical, &class.members);
        self.check_implements_contracts(&canonical, &class.implements);
        self.pop_scope();
    }

    fn resolve_class_expression(&mut self, class: &ClassExpression) {
        self.push_scope();
        if let Some(name) = &class.name {
            self.declare(name, BindingKind::Class, true);
            self.declare_type_name(
                name,
                TypeBindingKind::Class,
                Some(type_parameter_arity(&class.type_parameters)),
            );
            self.record_generic_type_parameters(&name.name, &class.type_parameters);
            self.register_class(
                &name.name,
                class.is_abstract,
                class.extends.as_ref(),
                &class.type_parameters,
                &class.implements,
                &class.members,
            );
            self.check_member_overrides(&name.name, &class.members);
        }
        self.resolve_type_parameters(&class.type_parameters);
        self.resolve_class_heritage(class.extends.as_ref(), &class.implements);
        let class_name = class
            .name
            .as_ref()
            .map(|name| name.name.as_str())
            .unwrap_or("");
        self.resolve_class_members(class_name, &class.members);
        self.check_implements_contracts(class_name, &class.implements);
        self.pop_scope();
    }

    fn resolve_class_heritage(&mut self, extends: Option<&ClassHeritage>, implements: &[TypeNode]) {
        if let Some(extends) = extends {
            match extends {
                ClassHeritage::Type(type_node) => self.resolve_type_node(type_node),
                ClassHeritage::Expression(expression) => self.resolve_expression(expression),
            }
        }
        for interface in implements {
            self.resolve_type_node(interface);
        }
    }

    fn resolve_class_members(&mut self, class_name: &str, members: &[ClassMember]) {
        let mut constructor_signatures = Vec::new();
        let mut method_signatures: HashMap<(String, bool), Vec<FunctionSignature>> = HashMap::new();

        for member in members {
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    if let Some(type_node) = &field.type_node {
                        self.resolve_type_node(type_node);
                    }
                    let Some(initializer) = &field.initializer else {
                        continue;
                    };
                    self.push_class_context(class_name, true, field.modifiers.is_static, false);
                    self.push_context(Context {
                        returns_allowed: false,
                        return_value_required: false,
                        return_type: None,
                        return_promise_type: None,
                        generator_yield: None,
                        await_allowed: false,
                        this_allowed: true,
                        super_allowed: true,
                        break_allowed: false,
                        continue_allowed: false,
                        catch_depth: 0,
                    });
                    self.resolve_expression(initializer);
                    self.pop_context();
                    self.pop_class_context();
                }
                ClassMemberKind::Method(method) => {
                    if let Some(name) = member_name_key(&method.name) {
                        let key = (name.clone(), method.modifiers.is_static);
                        let signature =
                            method_signature(&method.type_parameters, &method.parameters);
                        let signatures = method_signatures.entry(key).or_default();
                        if signatures.contains(&signature) {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                method.name.span(),
                                "duplicate-method-overload",
                                format!(
                                    "duplicate method overload `{}` with the same parameter signature",
                                    display_member_name(class_name, &name)
                                ),
                            ));
                        } else {
                            signatures.push(signature);
                        }
                    }
                    self.push_class_context(class_name, false, method.modifiers.is_static, false);
                    let inferred_return = self.resolve_callable(
                        &method.type_parameters,
                        &method.parameters,
                        method.return_type.as_ref(),
                        &method.body.statements,
                        true,
                        method.is_async,
                        method.is_generator,
                    );
                    if let (Some(inferred_return), Some(name)) =
                        (inferred_return, member_name_key(&method.name))
                    {
                        self.set_method_inferred_return(
                            class_name,
                            &name,
                            method.modifiers.is_static,
                            method.span,
                            inferred_return,
                        );
                    }
                    self.check_return_paths(
                        method.span,
                        method.return_type.as_ref(),
                        &method.body.statements,
                        method.is_async,
                        method.is_generator,
                        false,
                    );
                    self.pop_class_context();
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    if let Some(body) = &accessor.body {
                        self.push_class_context(
                            class_name,
                            false,
                            accessor.modifiers.is_static,
                            false,
                        );
                        self.resolve_callable(
                            &[],
                            &accessor.parameters,
                            accessor.return_type.as_ref(),
                            &body.statements,
                            true,
                            accessor.is_async,
                            false,
                        );
                        self.check_return_paths(
                            accessor.span,
                            accessor.return_type.as_ref(),
                            &body.statements,
                            accessor.is_async,
                            false,
                            false,
                        );
                        self.pop_class_context();
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    let signature = function_signature(&constructor.parameters);
                    if constructor_signatures.contains(&signature) {
                        let class_name = if class_name.is_empty() {
                            "anonymous class"
                        } else {
                            class_name
                        };
                        self.diagnostics.push(Diagnostic::error(
                            constructor.span,
                            format!(
                                "duplicate constructor in class `{}` with the same parameter signature",
                                class_name
                            ),
                        ));
                    } else {
                        constructor_signatures.push(signature);
                    }
                    self.push_class_context(class_name, true, false, true);
                    self.resolve_callable(
                        &constructor.type_parameters,
                        &constructor.parameters,
                        None,
                        &constructor.body.statements,
                        true,
                        false,
                        false,
                    );
                    self.pop_class_context();
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.push_class_context(class_name, false, true, false);
                    self.push_context(Context {
                        returns_allowed: false,
                        return_value_required: false,
                        return_type: None,
                        return_promise_type: None,
                        generator_yield: None,
                        await_allowed: false,
                        this_allowed: true,
                        super_allowed: true,
                        break_allowed: false,
                        continue_allowed: false,
                        catch_depth: 0,
                    });
                    self.resolve_block(&block.body);
                    self.pop_context();
                    self.pop_class_context();
                }
                ClassMemberKind::IndexSignature(signature) => {
                    self.resolve_type_node(&signature.parameter_type);
                    self.resolve_type_node(&signature.type_node);
                }
            }
        }
    }

    fn resolve_enum(&mut self, enum_declaration: &EnumDeclaration) {
        self.push_scope();
        self.resolve_type_parameters(&enum_declaration.type_parameters);
        for member in &enum_declaration.members {
            for argument in &member.type_arguments {
                self.resolve_type_node(argument);
            }
            if let Some(fields) = &member.fields {
                for field in fields {
                    self.resolve_type_node(&field.type_node);
                }
            }
            if let Some(initializer) = &member.initializer {
                self.resolve_expression(initializer);
            }
        }
        self.pop_scope();
    }

    fn resolve_arrow(
        &mut self,
        arrow: &ArrowFunctionExpression,
        contextual_function_type: Option<usize>,
    ) {
        let contextual_signature = contextual_function_type.and_then(|type_id| {
            let Some(StaticType::Function { signatures }) = self.types.get(type_id) else {
                return None;
            };
            (signatures.len() == 1).then(|| signatures[0].clone())
        });
        let contextual_return_type = contextual_signature
            .as_ref()
            .map(|signature| signature.return_type);
        let this_allowed = self.context().this_allowed;
        let annotated_return_type = arrow
            .return_type
            .as_ref()
            .and_then(|type_node| self.static_type_for_annotation(type_node));
        if let (Some(annotated), Some(contextual)) = (annotated_return_type, contextual_return_type)
        {
            if !matches!(
                self.types.get(contextual),
                Some(StaticType::Void | StaticType::Undefined)
            ) && !self.static_types_compatible(contextual, annotated)
            {
                self.diagnostics.push(Diagnostic::error_with_code(
                    arrow
                        .return_type
                        .as_ref()
                        .map_or(arrow.span, |type_node| type_node.span),
                    "return-type-mismatch",
                    format!(
                        "return value expects `{}`, but the callback annotation is `{}`",
                        self.display_static_type(contextual),
                        self.display_static_type(annotated)
                    ),
                ));
            }
        }
        let mut return_type_id = annotated_return_type.or(contextual_return_type);
        let mut return_promise_type = None;
        if arrow.is_async {
            if let Some(annotated) = return_type_id {
                if let Some(StaticType::Promise { value, .. }) = self.types.get(annotated) {
                    return_type_id = Some(*value);
                    return_promise_type = Some(annotated);
                }
            }
        }
        let tracks_promise_effects = self.begin_promise_effects(
            annotated_return_type.or(contextual_return_type),
            arrow.span,
            arrow.is_async,
        );
        self.push_context(Context {
            returns_allowed: true,
            return_value_required: arrow.return_type.as_ref().map_or_else(
                || {
                    contextual_return_type.is_some_and(|type_id| {
                        !matches!(
                            self.types.get(type_id),
                            Some(StaticType::Void | StaticType::Undefined)
                        )
                    })
                },
                |return_type| return_type_requires_value(Some(return_type), arrow.is_async),
            ),
            return_type: return_type_id,
            return_promise_type,
            generator_yield: None,
            await_allowed: arrow.is_async,
            this_allowed,
            super_allowed: self.context().super_allowed,
            break_allowed: false,
            continue_allowed: false,
            catch_depth: 0,
        });
        self.push_function_scope();
        self.resolve_type_parameters(&arrow.type_parameters);
        self.resolve_parameters(
            &arrow.parameters,
            contextual_signature
                .as_ref()
                .map(|signature| signature.parameters.as_slice()),
        );
        if let Some(return_type) = &arrow.return_type {
            self.resolve_type_node(return_type);
        }

        match &arrow.body {
            ArrowFunctionBody::Block(block) => {
                self.predeclare_scope_bindings(&block.statements);
                for statement in &block.statements {
                    self.resolve_statement(statement, false);
                }
                if let Some(Statement {
                    kind:
                        StatementKind::Expression(ExpressionStatement {
                            expression,
                            has_semicolon: false,
                            ..
                        }),
                    ..
                }) = block.statements.last()
                {
                    self.check_arrow_implicit_return(expression);
                }
                self.check_return_paths(
                    arrow.span,
                    arrow.return_type.as_ref(),
                    &block.statements,
                    arrow.is_async,
                    false,
                    true,
                );
            }
            ArrowFunctionBody::Expression(expression) => {
                self.resolve_expression(expression);
                self.check_arrow_implicit_return(expression);
            }
        }

        let inferred_errors = if tracks_promise_effects {
            self.finish_promise_effects()
        } else {
            None
        };
        let contextual_return_is_unknown = contextual_return_type.is_some_and(|return_type| {
            matches!(self.types.get(return_type), Some(StaticType::Unknown))
        });
        if arrow.return_type.is_none()
            && (contextual_return_type.is_none() || contextual_return_is_unknown)
        {
            let inferred_return = match &arrow.body {
                ArrowFunctionBody::Block(block) => self.infer_callable_return_type(
                    arrow.span,
                    &block.statements,
                    true,
                    arrow.is_async,
                ),
                ArrowFunctionBody::Expression(expression) => {
                    let value = self.static_type_for_expression(expression);
                    let success = value.and_then(|value| self.common_type_for_values(&[value]));
                    success.map(|success| {
                        if arrow.is_async {
                            let error = self.intern_type(StaticType::Never);
                            self.intern_type(StaticType::Promise {
                                value: success,
                                error,
                            })
                        } else {
                            success
                        }
                    })
                }
            };
            if let Some(inferred_return) = inferred_return {
                let inferred_return = if arrow.is_async {
                    self.merge_inferred_promise_errors(inferred_return, inferred_errors)
                } else {
                    inferred_return
                };
                self.arrow_return_overrides
                    .insert((arrow.span.start, arrow.span.end), inferred_return);
            }
        }
        if let Some(type_id) = self.arrow_function_static_type(arrow, contextual_signature.as_ref())
        {
            self.expression_static_types
                .insert((arrow.span.start, arrow.span.end), type_id);
        }
        self.pop_scope();
        self.pop_context();
    }

    fn check_arrow_implicit_return(&mut self, expression: &Expression) {
        if self.context().return_value_required {
            self.check_return_assignable(expression);
        }
    }

    fn resolve_type_alias(&mut self, type_alias: &TypeAliasDeclaration) {
        self.push_scope();
        self.resolve_type_parameters(&type_alias.type_parameters);
        self.resolve_type_node(&type_alias.type_node);
        self.pop_scope();
    }

    fn resolve_interface_member_signature(&mut self, method: &InterfaceMethodDeclaration) {
        self.push_scope();
        self.resolve_type_parameters(&method.type_parameters);
        for parameter in &method.parameters {
            if let Some(type_node) = &parameter.type_node {
                self.resolve_type_node(type_node);
            }
            if let Some(default_value) = &parameter.default_value {
                self.resolve_expression(default_value);
            }
            self.resolve_binding_pattern_defaults(&parameter.pattern);
        }
        if let Some(return_type) = &method.return_type {
            self.resolve_type_node(return_type);
        }
        self.pop_scope();
    }

    fn resolve_interface_member_types(&mut self, member: &InterfaceMember) {
        match &member.kind {
            InterfaceMemberKind::Field(field) => self.resolve_type_node(&field.type_node),
            InterfaceMemberKind::CallSignature(signature)
            | InterfaceMemberKind::ConstructSignature(signature) => {
                self.push_scope();
                self.resolve_type_parameters(&signature.type_parameters);
                for parameter in &signature.parameters {
                    if let Some(type_node) = &parameter.type_node {
                        self.resolve_type_node(type_node);
                    }
                    if let Some(default_value) = &parameter.default_value {
                        self.resolve_expression(default_value);
                    }
                    self.resolve_binding_pattern_defaults(&parameter.pattern);
                }
                self.resolve_type_node(&signature.return_type);
                self.pop_scope();
            }
            InterfaceMemberKind::Return(return_type) => {
                self.resolve_type_node(&return_type.type_node);
            }
            InterfaceMemberKind::IndexSignature(signature) => {
                self.resolve_type_node(&signature.parameter_type);
                self.resolve_type_node(&signature.type_node);
            }
            InterfaceMemberKind::Method(_)
            | InterfaceMemberKind::Getter(_)
            | InterfaceMemberKind::Setter(_)
            | InterfaceMemberKind::TypeAlias(_) => {}
        }
    }

    fn check_assignment_target(&mut self, target: &Expression) {
        match &target.kind {
            ExpressionKind::Identifier(identifier) => {
                if let Some(binding) = self.lookup(&identifier.name) {
                    if !binding.kind.is_assignable() {
                        self.diagnostics.push(Diagnostic::error(
                            identifier.span,
                            format!("cannot assign to `{}`", identifier.name),
                        ));
                    }
                }
            }
            ExpressionKind::Member {
                object, property, ..
            } => {
                self.check_readonly_member_assignment(object, property);
                self.check_std_namespace_assignment(object, property.span);
                self.check_namespace_member_assignment(object, &property.name, property.span);
            }
            ExpressionKind::Index { object, index, .. } => {
                self.check_std_namespace_assignment(object, index.span);
                if let ExpressionKind::StringLiteral(property) = &index.kind {
                    self.check_readonly_member_assignment_by_name(
                        object,
                        &property.value,
                        index.span,
                    );
                    self.check_namespace_member_assignment(object, &property.value, property.span);
                }
            }
            ExpressionKind::Parenthesized(inner) => self.check_assignment_target(inner),
            _ => {}
        }
    }

    fn resolve_assignment_target_expression(&mut self, target: &Expression) {
        match &target.kind {
            ExpressionKind::Index { object, index, .. } => {
                self.resolve_expression(object);
                if let ExpressionKind::StringLiteral(property) = &index.kind {
                    self.check_member_access(object, &property.value, property.span);
                    if property.value == "prototype" || property.value == "__proto__" {
                        self.diagnostics.push(Diagnostic::error(
                            property.span,
                            format!(
                                "prototype access `{}` is not available at the value level",
                                property.value
                            ),
                        ));
                    }
                }
                self.resolve_expression(index);
                self.check_sequence_index(object, index);
            }
            ExpressionKind::Parenthesized(inner) => {
                self.resolve_assignment_target_expression(inner);
            }
            _ => self.resolve_expression(target),
        }
    }

    fn check_std_namespace_assignment(&mut self, object: &Expression, span: Span) {
        let Some(namespace) = self.std_namespace_root(object) else {
            return;
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "readonly-assignment",
            format!("cannot assign to a member of standard library namespace `{namespace}`"),
        ));
    }

    fn check_namespace_member_assignment(
        &mut self,
        object: &Expression,
        property: &str,
        span: Span,
    ) {
        let Some(namespace) = self.resolve_namespace_path(object) else {
            return;
        };
        if self.std_namespaces.contains_key(&namespace) {
            return;
        }
        let Some(member) = self
            .namespace_members
            .get(&namespace)
            .and_then(|members| members.get(property))
            .cloned()
        else {
            return;
        };
        let root = namespace.split('.').next().unwrap_or(namespace.as_str());
        if self.readonly_namespace_roots.contains(root) {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "readonly-assignment",
                format!(
                    "cannot assign to read-only module namespace member `{namespace}.{property}`"
                ),
            ));
            return;
        }
        if member.kind == BindingKind::Let {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "readonly-assignment",
            format!(
                "cannot assign to namespace member `{namespace}.{property}` because it is not declared with `let`"
            ),
        ));
    }

    fn std_namespace_root(&self, expression: &Expression) -> Option<String> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier)
                if self
                    .std_namespaces
                    .get(&identifier.name)
                    .is_some_and(|namespace| namespace.has_value) =>
            {
                Some(identifier.name.clone())
            }
            ExpressionKind::Member { object, .. }
            | ExpressionKind::Index { object, .. }
            | ExpressionKind::Parenthesized(object) => self.std_namespace_root(object),
            _ => None,
        }
    }

    fn check_readonly_member_assignment(&mut self, object: &Expression, property: &Identifier) {
        self.check_readonly_member_assignment_by_name(object, &property.name, property.span);
    }

    fn check_readonly_member_assignment_by_name(
        &mut self,
        object: &Expression,
        property: &str,
        span: Span,
    ) {
        let Some(receiver) = self.known_receiver(object) else {
            return;
        };
        let Some((owner, is_static, _)) =
            self.find_member(&receiver.class_name, property, receiver.is_static)
        else {
            return;
        };
        if !self.is_readonly_field(&owner, property, is_static) {
            return;
        }

        if let Some(context) = self.class_context() {
            if context.readonly_initialization {
                let writes_own_field = context.name == owner;
                let same_staticness = context.is_static == is_static;
                if writes_own_field && same_staticness {
                    return;
                }
            }
        }

        {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "readonly-assignment",
                format!(
                    "cannot assign to readonly field `{}.{}` outside its initializer or constructor",
                    owner, property
                ),
            ));
        }
    }

    fn check_sequence_index(&mut self, object: &Expression, index: &Expression) {
        let Some(object_type) = self.static_type_for_expression(object) else {
            return;
        };
        let length = match self.types.get(object_type) {
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                Some(elements.len())
            }
            Some(StaticType::Array(_) | StaticType::ReadonlyArray(_)) => None,
            Some(StaticType::Literal(StaticLiteral::String(text))) => {
                let length = text.encode_utf16().count();
                if let Some(integer) = sequence_index_literal(index) {
                    match integer {
                        Some(integer) if integer >= 0 && integer < length as i128 => {}
                        Some(integer) => self.report_indexed_access_error(
                            index.span,
                            "indexed-access-out-of-bounds",
                            format!(
                                "string index {integer} is out of bounds; the string has {length} UTF-16 code unit(s)"
                            ),
                        ),
                        None => self.report_indexed_access_error(
                            index.span,
                            "invalid-index-type",
                            "string indices must be finite non-negative integers",
                        ),
                    }
                }
                return;
            }
            _ => return,
        };
        if let Some(integer) = sequence_index_literal(index) {
            self.check_sequence_literal_index(integer, length, index.span);
        } else if let Some(key) = self.static_type_for_expression(index) {
            self.check_sequence_key_type(key, length, index.span);
        }
    }

    fn tuple_index_type(&mut self, elements: &[usize], index: &Expression) -> Option<usize> {
        let element_at = |integer: i128| elements.get(usize::try_from(integer).ok()?).copied();
        if let Some(literal) = sequence_index_literal(index) {
            return element_at(literal?);
        }
        let key_type = self.static_type_for_expression(index);
        let keys = match key_type.and_then(|key| self.types.get(key)) {
            Some(StaticType::Literal(StaticLiteral::Number(value))) => {
                return element_at(literal_number_index(value)?);
            }
            Some(StaticType::Union(members)) => members.clone(),
            None | Some(StaticType::Number) => {
                return Some(self.intern_union(elements.iter().copied()));
            }
            _ => return None,
        };
        let mut selected = Vec::new();
        for key in keys {
            match self.types.get(key)? {
                StaticType::Number => return Some(self.intern_union(elements.iter().copied())),
                StaticType::Literal(StaticLiteral::Number(value)) => {
                    selected.push(element_at(literal_number_index(value)?)?)
                }
                _ => return None,
            }
        }
        Some(self.intern_union(selected))
    }

    fn check_sequence_key_type(&mut self, key: usize, length: Option<usize>, span: Span) {
        match self.types.get(key) {
            Some(StaticType::Number | StaticType::Never) => {}
            Some(StaticType::Literal(StaticLiteral::Number(value))) => {
                self.check_sequence_literal_index(literal_number_index(value), length, span);
            }
            Some(StaticType::Union(members)) => {
                for member in members.clone() {
                    self.check_sequence_key_type(member, length, span);
                }
            }
            _ => self.report_indexed_access_error(
                span,
                "invalid-index-type",
                "array and tuple indices must be numbers",
            ),
        }
    }

    fn check_sequence_literal_index(
        &mut self,
        integer: Option<i128>,
        length: Option<usize>,
        span: Span,
    ) {
        if let (Some(integer), Some(length)) = (integer, length) {
            if !(0..length as i128).contains(&integer) {
                self.report_indexed_access_error(
                    span,
                    "tuple-index-out-of-bounds",
                    format!(
                        "tuple index {integer} is out of bounds; the tuple has {length} element(s)"
                    ),
                );
            }
        } else if integer.is_none_or(|integer| integer < 0) {
            self.report_indexed_access_error(
                span,
                "invalid-index-type",
                "array and tuple literal indices must be finite non-negative integers",
            );
        }
    }

    fn enum_key_for_expression(&self, expression: &Expression) -> Option<String> {
        if let Some(identifier) = direct_identifier(expression) {
            let binding = self.lookup(&identifier.name)?;
            if !matches!(binding.kind, BindingKind::Enum | BindingKind::Import) {
                return None;
            }
            if let Some(canonical) = self
                .lookup_type_binding(&identifier.name)
                .and_then(|binding| binding.canonical)
                .filter(|name| self.enums.contains_key(name))
            {
                return Some(canonical.to_owned());
            }
            return self
                .enums
                .contains_key(&identifier.name)
                .then(|| identifier.name.clone());
        }
        let key = self.std_object_path(expression)?;
        self.enums.contains_key(&key).then_some(key)
    }

    fn canonical_enum_type_name(&self, name: &str) -> Option<String> {
        let canonical = self
            .lookup_type_binding(name)
            .and_then(|binding| binding.canonical)
            .filter(|canonical| self.enums.contains_key(canonical));
        canonical.or_else(|| self.enums.contains_key(name).then(|| name.to_owned()))
    }

    fn enum_type_with_arguments(&mut self, name: &str, arguments: Vec<usize>) -> usize {
        if arguments.is_empty() {
            self.intern_type(StaticType::Enum(name.to_owned()))
        } else {
            self.intern_type(StaticType::GenericEnum {
                name: name.to_owned(),
                arguments,
            })
        }
    }

    fn enum_member_call_type(
        &mut self,
        enum_name: &str,
        member: &str,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
    ) -> Option<usize> {
        let info = self.enums.get(enum_name)?.clone();
        let names = info.type_parameter_names.clone();
        if names.is_empty() {
            return Some(self.intern_type(StaticType::Enum(enum_name.to_owned())));
        }

        let generic_names = names.iter().cloned().collect::<HashSet<_>>();
        let mut substitutions = HashMap::new();
        for (name, argument) in names.iter().zip(type_arguments) {
            if let Some(type_id) = self.static_type_for_annotation(argument) {
                substitutions.insert(name.clone(), type_id);
            }
        }

        if let Some(fields) = info.payload_fields.get(member) {
            for (field, argument) in fields.iter().zip(arguments) {
                let CallArgument::Expression(expression) = argument else {
                    continue;
                };
                let Some(actual) = self.static_type_for_expression(expression) else {
                    continue;
                };
                if self
                    .infer_generic_type_arguments(field, actual, &generic_names, &mut substitutions)
                    .is_err()
                {
                    break;
                }
            }
        }

        for parameter in &info.type_parameters {
            if substitutions.contains_key(&parameter.name.name) {
                continue;
            }
            let Some(default) = &parameter.default else {
                continue;
            };
            if let Some(type_id) = self.static_type_for_annotation(default) {
                substitutions.insert(parameter.name.name.clone(), type_id);
            }
        }

        let arguments = names
            .iter()
            .map(|name| {
                substitutions
                    .get(name)
                    .copied()
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown))
            })
            .collect();
        Some(self.enum_type_with_arguments(enum_name, arguments))
    }

    fn check_tagged_enum_constructor_against_type(
        &mut self,
        expected: usize,
        expression: &Expression,
        span: Span,
        code: &str,
        subject: &str,
    ) -> bool {
        let expected_type = self.types.get(expected).cloned();
        let (expected_name, expected_arguments) = match expected_type {
            Some(StaticType::Enum(name)) => (name, Vec::new()),
            Some(StaticType::GenericEnum { name, arguments }) => (name, arguments),
            _ => return false,
        };
        let ExpressionKind::Call {
            callee,
            arguments,
            trailing_closure: None,
            ..
        } = &expression.kind
        else {
            return false;
        };
        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return false;
        };
        let Some(enum_name) = self.enum_key_for_expression(object) else {
            return false;
        };
        if enum_name != expected_name {
            return false;
        }
        let Some(info) = self.enums.get(&enum_name).cloned() else {
            return true;
        };
        let Some(fields) = info.payload_fields.get(&property.name).cloned() else {
            return true;
        };
        let substitutions = info
            .type_parameter_names
            .iter()
            .zip(expected_arguments)
            .map(|(name, argument)| (name.clone(), argument))
            .collect::<HashMap<_, _>>();
        for (field, argument) in fields.iter().zip(arguments) {
            let CallArgument::Expression(actual_expression) = argument else {
                continue;
            };
            let Some(field_type) =
                self.static_type_for_annotation_inner(field, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            let Some(actual_type) = self.static_type_for_expression(actual_expression) else {
                continue;
            };
            if self.static_types_compatible(field_type, actual_type) {
                continue;
            }
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                code,
                format!(
                    "{subject} expects `{}`, but a payload of enum member `{enum_name}.{}` receives `{}`",
                    self.display_static_type(expected),
                    property.name,
                    self.display_static_type(actual_type)
                ),
            ));
            return true;
        }
        true
    }

    fn enum_key_for_entity_name(&self, name: &EntityName) -> Option<String> {
        let qualified = name
            .segments
            .iter()
            .map(|segment| segment.name.as_str())
            .collect::<Vec<_>>()
            .join(".");
        if self.enums.contains_key(&qualified) {
            return Some(qualified);
        }
        let last = name.segments.last()?.name.as_str();
        self.enums.contains_key(last).then(|| last.to_owned())
    }

    fn std_object_path(&self, expression: &Expression) -> Option<String> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => self
                .std_namespaces
                .get(&identifier.name)
                .filter(|namespace| namespace.has_value)
                .map(|_| identifier.name.clone()),
            ExpressionKind::Member {
                object, property, ..
            } => {
                let base = self.std_object_path(object)?;
                self.std_namespaces
                    .get(&base)
                    .filter(|namespace| namespace.has_value)
                    .map(|_| format!("{base}.{}", property.name))
            }
            ExpressionKind::Parenthesized(inner) => self.std_object_path(inner),
            _ => None,
        }
    }

    fn check_enum_member_access(&mut self, object: &Expression, member: &Identifier) -> bool {
        let Some(enum_name) = self.enum_key_for_expression(object) else {
            return false;
        };
        let Some(info) = self.enums.get(&enum_name) else {
            return true;
        };
        if info.members.contains(&member.name) {
            return true;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            member.span,
            "unknown-enum-member",
            format!("enum `{enum_name}` has no member `{}`", member.name),
        ));
        true
    }

    fn check_enum_payload_arity(
        &mut self,
        callee: &Expression,
        arguments: &[CallArgument],
        trailing_closure: bool,
    ) {
        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return;
        };
        let Some(enum_name) = self.enum_key_for_expression(object) else {
            return;
        };
        let Some(info) = self.enums.get(&enum_name) else {
            return;
        };
        if !info.members.contains(&property.name) {
            return;
        }
        let payload_fields = info
            .payload_fields
            .get(&property.name)
            .cloned()
            .unwrap_or_default();
        let type_parameters = info.type_parameters.clone();
        let type_parameter_names = info.type_parameter_names.clone();
        let Some(expected) = info.payload_arities.get(&property.name).copied() else {
            return;
        };
        if arguments
            .iter()
            .any(|argument| matches!(argument, CallArgument::Spread(_)))
        {
            return;
        }
        let provided = arguments.len() + usize::from(trailing_closure);
        if provided != expected {
            self.diagnostics.push(Diagnostic::error_with_code(
                callee.span,
                "enum-payload-arity",
                format!(
                    "enum member `{enum_name}.{}` expects {expected} payload value(s), but {provided} were provided",
                    property.name
                ),
            ));
        }
        if trailing_closure || payload_fields.len() != arguments.len() {
            return;
        }
        let generic_names = type_parameter_names.into_iter().collect::<HashSet<_>>();
        let mut substitutions = HashMap::new();
        for (index, (argument, field_type)) in arguments.iter().zip(&payload_fields).enumerate() {
            let CallArgument::Expression(expression) = argument else {
                continue;
            };
            let Some(actual_type) = self.static_type_for_expression(expression) else {
                continue;
            };
            if self
                .infer_generic_type_arguments(
                    field_type,
                    actual_type,
                    &generic_names,
                    &mut substitutions,
                )
                .is_err()
            {
                continue;
            }
            if type_node_has_unresolved_parameter(field_type, &type_parameters, &substitutions) {
                continue;
            }
            let Some(expected_type) = self.static_type_for_annotation_inner(
                field_type,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            if self.static_types_compatible(expected_type, actual_type) {
                continue;
            }
            self.diagnostics.push(Diagnostic::error_with_code(
                expression.span,
                "enum-payload-type",
                format!(
                    "payload {} of enum member `{enum_name}.{}` expects `{}`, but received `{}`",
                    index + 1,
                    property.name,
                    self.display_static_type(expected_type),
                    self.display_static_type(actual_type)
                ),
            ));
        }
    }

    fn check_prototype_api_call(&mut self, callee: &Expression) {
        let (object, property, span) = match &callee.kind {
            ExpressionKind::Member {
                object, property, ..
            } => (object.as_ref(), property.name.as_str(), property.span),
            ExpressionKind::Index { object, index, .. } => {
                let ExpressionKind::StringLiteral(property) = &index.kind else {
                    return;
                };
                (object.as_ref(), property.value.as_str(), property.span)
            }
            _ => return,
        };
        if !matches!(property, "create" | "setPrototypeOf" | "getPrototypeOf") {
            return;
        }
        let Some(identifier) = direct_identifier(object) else {
            return;
        };
        if identifier.name != "Object" {
            return;
        }
        let Some(binding) = self.lookup("Object") else {
            return;
        };
        let canonical = self
            .lookup_type_binding("Object")
            .and_then(|binding| binding.canonical);
        let is_global_object = binding.kind == BindingKind::Builtin
            || (binding.kind == BindingKind::Import && canonical.as_deref() == Some("Object"));
        if !is_global_object {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "prototype-api",
            format!(
                "`Object.{property}()` is not available because prototype-chain programming is not part of the language"
            ),
        ));
    }

    fn resolve_expression(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => self.resolve_identifier(identifier),
            ExpressionKind::Member {
                object,
                property,
                optional: _,
            } => {
                self.check_forbidden_function_member(object, property);
                let namespace_member = self.check_namespace_value_member(object, property);
                let enum_member =
                    !namespace_member && self.check_enum_member_access(object, property);
                self.resolve_expression(object);
                if !namespace_member && !enum_member {
                    self.check_member_access(object, &property.name, property.span);
                }
                if property.name == "prototype" || property.name == "__proto__" {
                    self.diagnostics.push(Diagnostic::error(
                        property.span,
                        format!(
                            "prototype access `{}` is not available at the value level",
                            property.name
                        ),
                    ));
                }
            }
            ExpressionKind::Index {
                object,
                index,
                optional: _,
            } => {
                self.resolve_expression(object);
                if let ExpressionKind::StringLiteral(property) = &index.kind {
                    self.check_member_access(object, &property.value, property.span);
                    if property.value == "prototype" || property.value == "__proto__" {
                        self.diagnostics.push(Diagnostic::error(
                            property.span,
                            format!(
                                "prototype access `{}` is not available at the value level",
                                property.value
                            ),
                        ));
                    }
                } else {
                    self.check_index_read(object, index, expression.span);
                }
                self.resolve_expression(index);
                self.check_sequence_index(object, index);
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                optional: _,
            } => {
                self.check_callable_expression(callee);
                if matches!(&callee.kind, ExpressionKind::Super) {
                    self.check_super_constructor_access(callee.span);
                }
                self.check_prototype_api_call(callee);
                if !self.resolve_direct_callee(callee, false) {
                    self.resolve_expression(callee);
                }
                for type_argument in type_arguments {
                    self.resolve_type_node(type_argument);
                }
                self.check_generic_call_arguments(callee, type_arguments);
                self.check_enum_payload_arity(callee, arguments, trailing_closure.is_some());
                for (index, argument) in arguments.iter().enumerate() {
                    self.resolve_call_argument_with_context(
                        callee,
                        argument,
                        index,
                        false,
                        arguments,
                        type_arguments,
                    );
                }
                if let Some(closure) = trailing_closure {
                    let contextual_function = self.contextual_callback_function_type(
                        callee,
                        arguments.len(),
                        false,
                        arguments,
                        type_arguments,
                    );
                    self.resolve_arrow(closure, contextual_function);
                }
                self.check_call_argument_count(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    false,
                );
                self.check_namespace_value_call(
                    callee,
                    arguments,
                    trailing_closure.as_deref(),
                    false,
                );
                self.check_implicit_generic_call(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.is_some(),
                );
                self.check_method_call_contracts(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                );
                self.check_interface_call_contracts(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    false,
                );
                self.check_promise_static_call(callee, arguments);
                self.check_promise_method_call(callee, arguments, trailing_closure.as_deref());
            }
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            self.resolve_expression(expression);
                        }
                        ArrayElement::Spread(spread) => {
                            self.resolve_expression(&spread.argument);
                            self.check_spread_operand(spread);
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => self.resolve_expression(inner),
            ExpressionKind::Unary { operand, operator } => {
                self.resolve_expression(operand);
                self.check_unary_operator(operand, *operator, expression.span);
            }
            ExpressionKind::Update {
                operator, operand, ..
            } => {
                self.check_assignment_target(operand);
                self.resolve_expression(operand);
                self.check_update_operator(operand, *operator, expression.span);
            }
            ExpressionKind::Binary {
                left,
                right,
                operator,
            } => {
                self.resolve_expression(left);
                self.resolve_expression(right);
                self.check_binary_operator(left, right, *operator, expression.span);
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                self.resolve_expression(value);
                self.resolve_type_node(type_node);
                self.check_runtime_target(type_node);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.resolve_expression(condition);
                self.resolve_expression(when_true);
                self.resolve_expression(when_false);
            }
            ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                self.check_assignment_target(target);
                self.resolve_assignment_target_expression(target);
                let expected = self.assignment_target_type(target);
                self.resolve_expression(value);
                if *operator == AssignmentOperator::Assign {
                    if matches!(
                        &target.kind,
                        ExpressionKind::Index { index, .. }
                            if !matches!(index.kind, ExpressionKind::StringLiteral(_))
                    ) {
                        self.check_index_write(target, Some(value), expression.span);
                    } else {
                        self.check_expression_assignable(
                            expected,
                            value,
                            value.span,
                            "assignment-type-mismatch",
                            "assignment",
                        );
                    }
                } else {
                    self.check_compound_assignment(target, value, *operator, expression.span);
                }
            }
            ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                if !self.resolve_direct_callee(callee, true) {
                    self.resolve_expression(callee);
                }
                self.check_qualified_constructor(callee);
                for type_argument in type_arguments {
                    self.resolve_type_node(type_argument);
                }
                self.check_generic_call_arguments(callee, type_arguments);
                for (index, argument) in arguments.iter().enumerate() {
                    self.resolve_call_argument_with_context(
                        callee,
                        argument,
                        index,
                        true,
                        arguments,
                        type_arguments,
                    );
                }
                if let Some(closure) = trailing_closure {
                    let contextual_function = self.contextual_callback_function_type(
                        callee,
                        arguments.len(),
                        true,
                        arguments,
                        type_arguments,
                    );
                    self.resolve_arrow(closure, contextual_function);
                }
                self.check_call_argument_count(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    true,
                );
                self.check_namespace_value_call(
                    callee,
                    arguments,
                    trailing_closure.as_deref(),
                    true,
                );
                self.check_implicit_generic_call(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.is_some(),
                );
                self.check_interface_call_contracts(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    true,
                );
            }
            ExpressionKind::Await(inner) => {
                if !self.context().await_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        expression.span,
                        "`await` is only allowed at module top level or inside an async function",
                    ));
                }
                self.resolve_expression(inner);
                if let Some(type_id) = self.static_type_for_expression(inner) {
                    self.record_promise_errors(type_id, true);
                } else {
                    self.record_unknown_promise_error();
                }
            }
            ExpressionKind::Arrow(arrow) => self.resolve_arrow(arrow, None),
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.resolve_expression(argument);
                    if let Some(expected) = self.context().generator_yield {
                        self.check_expression_assignable(
                            Some(expected),
                            argument,
                            argument.span,
                            "yield-type-mismatch",
                            "yield value",
                        );
                    }
                }
            }
            ExpressionKind::Function(function) => {
                self.resolve_callable(
                    &function.type_parameters,
                    &function.parameters,
                    function.return_type.as_ref(),
                    &function.body.statements,
                    false,
                    function.is_async,
                    function.is_generator,
                );
                self.check_return_paths(
                    function.span,
                    function.return_type.as_ref(),
                    &function.body.statements,
                    function.is_async,
                    function.is_generator,
                    false,
                );
            }
            ExpressionKind::Class(class) => self.resolve_class_expression(class),
            ExpressionKind::Import(import) => self.resolve_expression(&import.argument),
            ExpressionKind::As {
                expression,
                type_node,
            } => {
                self.resolve_expression(expression);
                self.resolve_type_node(type_node);
                let expected = self.static_type_for_annotation(type_node);
                if expected.is_some_and(|type_id| {
                    matches!(self.types.get(type_id), Some(StaticType::Unknown))
                }) {
                    return;
                }
                let source_type = self.static_type_for_expression(expression);
                if expected.is_none()
                    && source_type.is_none()
                    && self.cast_preserves_unresolved_type(expression, type_node)
                {
                    return;
                }
                if let (Some(expected), Some(source_type)) = (expected, source_type) {
                    let target_domain = self.expand_cast_domain(expected, &mut HashSet::new());
                    let source_domain = self.expand_cast_domain(source_type, &mut HashSet::new());
                    if self.static_types_compatible(target_domain, source_domain) {
                        self.check_constructor_interface_static_members(
                            expected,
                            expression,
                            "impossible-cast",
                            "checked cast",
                        );
                        return;
                    }
                    if !self.static_types_castable(target_domain, source_domain) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            expression.span,
                            "impossible-cast",
                            format!(
                                "checked cast expects `{}`, but received `{}`",
                                self.display_static_type(expected),
                                self.display_static_type(source_type)
                            ),
                        ));
                        return;
                    }
                }
                self.check_runtime_target(type_node);
            }
            ExpressionKind::Match(match_expression) => {
                self.resolve_expression(&match_expression.subject);
                let subject_type = self.static_type_for_expression(&match_expression.subject);
                let mut analysis = MatchValueInfo {
                    exits: !match_expression.arms.is_empty(),
                    ..MatchValueInfo::default()
                };
                for arm in &match_expression.arms {
                    self.push_scope();
                    self.resolve_pattern_types(&arm.pattern);
                    self.declare_match_pattern_bindings(&arm.pattern);
                    let narrowed_subject =
                        self.narrow_match_subject_type(subject_type, &arm.pattern);
                    if let Some(identifier) = direct_identifier(&match_expression.subject) {
                        if !match_pattern_binds_name(&arm.pattern, &identifier.name) {
                            if let Some(binding) = self.lookup(&identifier.name) {
                                if !self.current_scope_contains(&identifier.name) {
                                    self.declare(identifier, binding.kind, true);
                                }
                                self.set_binding_type(&identifier.name, narrowed_subject);
                            }
                        }
                    }
                    self.apply_match_pattern_types(&arm.pattern, subject_type);
                    if let Some(guard) = &arm.guard {
                        self.resolve_expression(guard);
                    }
                    let arm_info = match &arm.body {
                        MatchArmBody::Expression(expression) => {
                            self.resolve_expression(expression);
                            if let Some(type_id) = self.static_type_for_expression(expression) {
                                MatchValueInfo {
                                    values: vec![type_id],
                                    ..MatchValueInfo::default()
                                }
                            } else {
                                MatchValueInfo {
                                    unknown: true,
                                    ..MatchValueInfo::default()
                                }
                            }
                        }
                        MatchArmBody::Block(block) => self.resolve_match_arm_block(block),
                    };
                    analysis.values.extend(arm_info.values);
                    analysis.exits &= arm_info.exits;
                    analysis.missing |= arm_info.missing;
                    analysis.unknown |= arm_info.unknown;
                    if analysis.missing_span.is_none() {
                        analysis.missing_span = arm_info.missing_span;
                    }
                    self.pop_scope();
                }
                self.match_value_cache.insert(
                    (match_expression.span.start, match_expression.span.end),
                    analysis,
                );
                self.check_match_exhaustiveness(match_expression);
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.resolve_expression(expression);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.resolve_expression(&interpolation.expression);
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => {
                self.resolve_annotation_types(annotation);
            }
            ExpressionKind::This => {
                if !self.context().this_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        expression.span,
                        "`this` is only available inside class members or an arrow function that captures one",
                    ));
                }
            }
            ExpressionKind::Super => {
                if !self.context().super_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        expression.span,
                        "`super` is only available inside class members or an arrow function that captures one",
                    ));
                }
            }
            ExpressionKind::NumberLiteral(_)
            | ExpressionKind::BigIntLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral => {}
        }
    }

    fn check_forbidden_function_member(&mut self, object: &Expression, property: &Identifier) {
        if !matches!(property.name.as_str(), "call" | "apply" | "bind") {
            return;
        }
        if self.is_function_value(object) || self.is_std_value(object, "Function") {
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "function-prototype-api",
                format!(
                    "`Function.prototype.{}` is not available; function values cannot be rebound",
                    property.name
                ),
            ));
        }
    }

    fn is_function_value(&mut self, expression: &Expression) -> bool {
        let direct = match &expression.kind {
            ExpressionKind::Parenthesized(inner) => return self.is_function_value(inner),
            ExpressionKind::Arrow(_) | ExpressionKind::Function(_) => true,
            _ => false,
        };
        if direct {
            return true;
        }
        self.static_type_for_expression(expression)
            .and_then(|type_id| self.types.get(type_id).cloned())
            .is_some_and(|static_type| matches!(static_type, StaticType::Function { .. }))
            || match &expression.kind {
                ExpressionKind::Identifier(identifier) => self
                    .lookup(&identifier.name)
                    .is_some_and(|binding| binding.kind == BindingKind::Function),
                _ => false,
            }
    }

    fn is_std_value(&self, expression: &Expression, name: &str) -> bool {
        self.std_value_name(expression) == Some(name)
    }

    fn check_callable_expression(&mut self, callee: &Expression) {
        let callee = match &callee.kind {
            ExpressionKind::Parenthesized(inner) => inner.as_ref(),
            _ => callee,
        };
        if matches!(
            callee.kind,
            ExpressionKind::Member { .. } | ExpressionKind::Super
        ) {
            return;
        }
        let Some(type_id) = self.static_type_for_expression(callee) else {
            return;
        };
        let Some(static_type) = self.types.get(type_id) else {
            return;
        };
        let non_callable = matches!(
            static_type,
            StaticType::Void
                | StaticType::Null
                | StaticType::Undefined
                | StaticType::Object
                | StaticType::Tuple(_)
                | StaticType::ReadonlyTuple(_)
                | StaticType::Array(_)
                | StaticType::ReadonlyArray(_)
                | StaticType::Promise { .. }
                | StaticType::Class(_)
                | StaticType::GenericClass { .. }
                | StaticType::Boolean
                | StaticType::Number
                | StaticType::String
                | StaticType::BigInt
                | StaticType::Symbol
                | StaticType::Literal(_)
                | StaticType::Enum(_)
                | StaticType::GenericEnum { .. }
        );
        if non_callable {
            self.diagnostics.push(Diagnostic::error_with_code(
                callee.span,
                "not-callable",
                format!(
                    "value of type `{}` is not callable",
                    self.display_static_type(type_id)
                ),
            ));
        }
    }

    fn resolve_namespace_path(&mut self, expression: &Expression) -> Option<String> {
        match &expression.kind {
            ExpressionKind::Parenthesized(inner) => self.resolve_namespace_path(inner),
            ExpressionKind::Identifier(identifier) => {
                let is_namespace = self.namespace_members.contains_key(&identifier.name)
                    || self
                        .lookup(&identifier.name)
                        .is_some_and(|binding| binding.kind == BindingKind::Namespace);
                if !is_namespace {
                    return None;
                }
                Some(identifier.name.clone())
            }
            ExpressionKind::Member {
                object, property, ..
            } => {
                let base = self.resolve_namespace_path(object)?;
                if self.std_namespaces.contains_key(&base) {
                    return None;
                }
                let member = self
                    .namespace_members
                    .get(&base)
                    .and_then(|members| members.get(&property.name))
                    .cloned();
                let Some(member) = member else {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        property.span,
                        "namespace-member-missing",
                        format!("namespace `{base}` has no member `{}`", property.name),
                    ));
                    return None;
                };
                if !member.exported && !self.inside_namespace(&base) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        property.span,
                        "namespace-member-not-exported",
                        format!(
                            "namespace member `{base}.{}` is not exported",
                            property.name
                        ),
                    ));
                    return None;
                }
                (member.kind == BindingKind::Namespace)
                    .then(|| join_namespace_path(&base, &property.name))
            }
            _ => None,
        }
    }

    fn check_namespace_value_member(&mut self, object: &Expression, property: &Identifier) -> bool {
        let Some(base) = self.resolve_namespace_path(object) else {
            return false;
        };
        let root = base.split('.').next().unwrap_or(base.as_str());
        if self.type_only_namespaces.contains(root) {
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "type-only-namespace-value",
                format!(
                    "namespace import `{root}` is type-only and cannot access `{}` as a value",
                    property.name
                ),
            ));
            return true;
        }
        if let Some(namespace) = self.std_namespaces.get(&base).cloned() {
            self.check_std_namespace_value_access(&namespace, property);
            return true;
        }
        let member = self
            .namespace_members
            .get(&base)
            .and_then(|members| members.get(&property.name))
            .cloned();
        let Some(member) = member else {
            if self.lookup(&base).is_some_and(|binding| {
                matches!(binding.kind, BindingKind::Class | BindingKind::Enum)
            }) {
                return false;
            }
            let qualified = join_namespace_path(&base, &property.name);
            if self.unavailable_functions.contains(&qualified) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    property.span,
                    "conditional-implementation-unavailable",
                    format!(
                        "no conditional implementation of `{qualified}` is available for target `{}`",
                        self.target
                    ),
                ));
                return true;
            }
            if self.namespace_members.contains_key(&qualified) {
                return true;
            }
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "namespace-member-missing",
                format!("namespace `{base}` has no member `{}`", property.name),
            ));
            return true;
        };
        if !member.exported && !self.inside_namespace(&base) {
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "namespace-member-not-exported",
                format!(
                    "namespace member `{base}.{}` is not exported",
                    property.name
                ),
            ));
        }
        true
    }

    fn check_std_namespace_value_access(
        &mut self,
        namespace: &StdNamespaceImport,
        property: &Identifier,
    ) {
        let Some(export) = namespace
            .exports
            .iter()
            .find(|export| export.name == property.name)
        else {
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "unknown-std-export",
                format!(
                    "standard module `{}` does not export `{}`",
                    namespace.specifier, property.name
                ),
            ));
            return;
        };
        if export.kind == stdlib::StdExportKind::Type {
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "std-type-only-access",
                format!(
                    "`{}` is a type-only export of `{}` and cannot be used as a value",
                    property.name, namespace.specifier
                ),
            ));
        }
    }

    fn check_qualified_constructor(&mut self, callee: &Expression) {
        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return;
        };
        let Some(base) = self.resolve_namespace_path(object) else {
            return;
        };
        if let Some(namespace) = self.std_namespaces.get(&base).cloned() {
            let Some(export) = namespace
                .exports
                .iter()
                .find(|export| export.name == property.name)
            else {
                return;
            };
            if export.kind != stdlib::StdExportKind::Type && !export.constructible {
                self.diagnostics.push(Diagnostic::error_with_code(
                    property.span,
                    "not-constructible",
                    format!(
                        "value `{base}.{}` does not have a construct signature",
                        property.name
                    ),
                ));
            }
            return;
        }
        let Some(member) = self
            .namespace_members
            .get(&base)
            .and_then(|members| members.get(&property.name))
            .cloned()
        else {
            return;
        };
        if member.kind != BindingKind::Class || !member.constructible {
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "not-constructible",
                format!(
                    "value `{base}.{}` does not have a construct signature",
                    property.name
                ),
            ));
            return;
        }
        let class_name = match member.declaration.as_ref() {
            Some(NamespaceValueDeclaration::Class { canonical }) => canonical.clone(),
            _ => join_namespace_path(&base, &property.name),
        };
        self.check_constructor_access(&class_name, false, member.span);
    }

    fn resolve_pattern_types(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Type { type_node, .. } => self.resolve_type_node(type_node),
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.resolve_pattern_types(alternative);
                }
            }
            PatternKind::Array(array) => {
                for element in &array.elements {
                    self.resolve_pattern_types(element);
                }
            }
            PatternKind::Enum {
                name,
                member,
                payload,
            } => {
                if let Some(enum_name) = self.enum_key_for_entity_name(name) {
                    if let Some(info) = self.enums.get(&enum_name) {
                        if !info.members.contains(&member.name) {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                member.span,
                                "unknown-enum-member",
                                format!("enum `{enum_name}` has no member `{}`", member.name),
                            ));
                        } else if let (Some(payload), Some(expected)) = (
                            payload.as_deref(),
                            info.payload_arities.get(&member.name).copied(),
                        ) {
                            if payload.len() != expected {
                                self.diagnostics.push(Diagnostic::error_with_code(
                                    member.span,
                                    "enum-payload-arity",
                                    format!(
                                        "enum member `{enum_name}.{}` expects {expected} payload value(s), but {} were provided",
                                        member.name,
                                        payload.len()
                                    ),
                                ));
                            }
                        }
                    }
                }
                if let Some(payload) = payload {
                    for element in payload {
                        self.resolve_pattern_types(element);
                    }
                }
            }
            PatternKind::Rest(inner) => self.resolve_pattern_types(inner),
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Binding(_)
            | PatternKind::Literal(_)
            | PatternKind::SpecialConstant(_) => {}
        }
    }

    fn resolve_annotation_types(&mut self, annotation: &Annotation) {
        for argument in &annotation.arguments {
            match argument {
                AnnotationArgument::Type(type_node) => self.resolve_type_node(type_node),
                AnnotationArgument::Expression(expression) => self.resolve_expression(expression),
                AnnotationArgument::Spread(spread) => self.resolve_expression(&spread.argument),
            }
        }
    }

    fn resolve_export_lists(&mut self, statements: &[Statement]) {
        for statement in statements {
            let StatementKind::Export(export) = &statement.kind else {
                continue;
            };
            match &export.kind {
                ExportKind::Named {
                    is_type_only,
                    specifiers,
                    source: Some(source),
                } => self.resolve_std_named_reexport(*is_type_only, specifiers, source),
                ExportKind::Named {
                    is_type_only,
                    specifiers,
                    source: None,
                } => {
                    for specifier in specifiers {
                        let Some(local) = specifier.local.as_identifier() else {
                            continue;
                        };
                        let is_type_only = *is_type_only || specifier.is_type_only;
                        let exists = if is_type_only {
                            self.lookup_type_name(&local.name)
                        } else {
                            self.lookup(&local.name).is_some() || self.lookup_type_name(&local.name)
                        };
                        if !exists {
                            self.diagnostics.push(Diagnostic::error(
                                local.span,
                                if is_type_only {
                                    format!("cannot find exported type `{}`", local.name)
                                } else {
                                    format!("cannot find exported name `{}`", local.name)
                                },
                            ));
                        }
                    }
                }
                ExportKind::All { source, .. } => {
                    self.resolve_std_reexport_source(source);
                }
                _ => {}
            }
        }
    }

    fn resolve_std_named_reexport(
        &mut self,
        export_is_type_only: bool,
        specifiers: &[ExportSpecifier],
        source: &StringLiteral,
    ) {
        let Some(exports) = self.resolve_std_reexport_source(source) else {
            return;
        };
        for specifier in specifiers {
            let imported = module_export_name(&specifier.local);
            let Some(export) = exports.iter().find(|export| export.name == imported) else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    specifier.local.span(),
                    "unknown-std-export",
                    format!(
                        "standard module `{}` does not export `{imported}`",
                        source.value
                    ),
                ));
                continue;
            };
            if (export_is_type_only || specifier.is_type_only)
                && export.kind == stdlib::StdExportKind::Value
            {
                self.diagnostics.push(Diagnostic::error_with_code(
                    specifier.local.span(),
                    "std-value-only-type-export",
                    format!(
                        "`{imported}` is a value-only export of `{}` and cannot be re-exported with `type`",
                        source.value
                    ),
                ));
            }
        }
    }

    fn resolve_std_reexport_source(
        &mut self,
        source: &StringLiteral,
    ) -> Option<&'static [stdlib::StdExport]> {
        if !stdlib::is_std_specifier(&source.value) {
            return None;
        }
        let exports = stdlib::module_exports(&source.value);
        if exports.is_none() {
            self.diagnostics.push(Diagnostic::error_with_code(
                source.span,
                "unknown-std-module",
                format!("unknown standard module `{}`", source.value),
            ));
        }
        exports
    }
}

fn match_pattern_binding_types(
    resolver: &mut Resolver,
    pattern: &Pattern,
    subject_type: Option<usize>,
) -> HashMap<String, usize> {
    let mut types = HashMap::new();
    match &pattern.kind {
        PatternKind::Binding(identifier) => {
            if let Some(type_id) = subject_type {
                types.insert(identifier.name.clone(), type_id);
            }
        }
        PatternKind::Type {
            binding: Some(identifier),
            type_node,
        } => {
            let pattern_type = resolver.static_type_for_annotation(type_node);
            let binding_type = resolver
                .narrow_to_pattern_type(subject_type, pattern_type)
                .or(pattern_type);
            if let Some(type_id) = binding_type {
                types.insert(identifier.name.clone(), type_id);
            }
        }
        PatternKind::Or(alternatives)
        | PatternKind::Array(ArrayPattern {
            elements: alternatives,
            ..
        }) => {
            for alternative in alternatives {
                for (name, type_id) in
                    match_pattern_binding_types(resolver, alternative, subject_type)
                {
                    types.insert(name, type_id);
                }
            }
        }
        PatternKind::Enum {
            payload: Some(payload),
            ..
        } => {
            for element in payload {
                for (name, type_id) in match_pattern_binding_types(resolver, element, subject_type)
                {
                    types.insert(name, type_id);
                }
            }
        }
        PatternKind::Rest(inner) => {
            for (name, type_id) in match_pattern_binding_types(resolver, inner, subject_type) {
                types.insert(name, type_id);
            }
        }
        PatternKind::Wildcard
        | PatternKind::Hole
        | PatternKind::Literal(_)
        | PatternKind::SpecialConstant(_)
        | PatternKind::Type { binding: None, .. }
        | PatternKind::Enum { payload: None, .. } => {}
    }
    types
}

fn alternative_span(alternatives: &[Pattern]) -> Span {
    match alternatives {
        [first, .., last] => Span::new(first.span.start, last.span.end),
        [only] => only.span,
        [] => Span::new(0, 0),
    }
}

fn import_bindings(import: &ImportDeclaration) -> Vec<&Identifier> {
    if import.is_type_only {
        return Vec::new();
    }

    let mut bindings = Vec::new();
    if let Some(default_import) = &import.default_import {
        bindings.push(default_import);
    }
    if let Some(namespace_import) = &import.namespace_import {
        bindings.push(namespace_import);
    }
    for specifier in &import.named_imports {
        if specifier.is_type_only {
            continue;
        }
        let local = specifier
            .local
            .as_ref()
            .or_else(|| specifier.imported.as_identifier())
            .expect("string import names require an explicit local binding");
        bindings.push(local);
    }
    bindings
}

fn module_export_name(name: &ModuleExportName) -> &str {
    match name {
        ModuleExportName::Identifier(identifier) => &identifier.name,
        ModuleExportName::String(string) => &string.value,
    }
}

fn import_type_bindings(import: &ImportDeclaration) -> Vec<&Identifier> {
    let mut bindings = Vec::new();
    if let Some(default_import) = &import.default_import {
        bindings.push(default_import);
    }
    if let Some(namespace_import) = &import.namespace_import {
        bindings.push(namespace_import);
    }
    for specifier in &import.named_imports {
        let local = specifier
            .local
            .as_ref()
            .or_else(|| specifier.imported.as_identifier())
            .expect("string import names require an explicit local binding");
        bindings.push(local);
    }
    bindings
}

#[derive(Default)]
struct CollectedReturnValues<'a> {
    values: Vec<&'a Expression>,
    bare_return: bool,
}

fn collect_return_values<'a>(
    statements: &'a [Statement],
    implicit_tail: bool,
    collected: &mut CollectedReturnValues<'a>,
) {
    for (index, statement) in statements.iter().enumerate() {
        match &statement.kind {
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    collected.values.push(argument);
                } else {
                    collected.bare_return = true;
                }
            }
            StatementKind::Block(block) => {
                collect_return_values(&block.statements, false, collected);
            }
            StatementKind::If(if_statement) => {
                collect_return_values_from_statement(&if_statement.then_branch, collected);
                if let Some(else_branch) = &if_statement.else_branch {
                    collect_return_values_from_statement(else_branch, collected);
                }
            }
            StatementKind::While(while_statement) => {
                collect_return_values_from_statement(&while_statement.body, collected);
            }
            StatementKind::DoWhile(do_while_statement) => {
                collect_return_values_from_statement(&do_while_statement.body, collected);
            }
            StatementKind::For(for_statement) => {
                collect_return_values_from_statement(&for_statement.body, collected);
            }
            StatementKind::ForIn(for_in_statement) => {
                collect_return_values_from_statement(&for_in_statement.body, collected);
            }
            StatementKind::ForOf(for_of_statement) => {
                collect_return_values_from_statement(&for_of_statement.body, collected);
            }
            StatementKind::Try(try_statement) => {
                collect_return_values(&try_statement.body.statements, false, collected);
                for catch_clause in &try_statement.catch_clauses {
                    collect_return_values(&catch_clause.body.statements, false, collected);
                }
                if let Some(finally_body) = &try_statement.finally_body {
                    collect_return_values(&finally_body.statements, false, collected);
                }
            }
            StatementKind::Expression(expression_statement) => {
                if implicit_tail
                    && index + 1 == statements.len()
                    && !expression_statement.has_semicolon
                {
                    collected.values.push(&expression_statement.expression);
                } else if let ExpressionKind::Match(match_expression) =
                    &expression_statement.expression.kind
                {
                    for arm in &match_expression.arms {
                        if let MatchArmBody::Block(block) = &arm.body {
                            collect_return_values(&block.statements, false, collected);
                        }
                    }
                }
            }
            StatementKind::Import(_)
            | StatementKind::Export(_)
            | StatementKind::Function(_)
            | StatementKind::Class(_)
            | StatementKind::Enum(_)
            | StatementKind::Interface(_)
            | StatementKind::TypeAlias(_)
            | StatementKind::Namespace(_)
            | StatementKind::Annotation(_)
            | StatementKind::Macro(_)
            | StatementKind::DeclareGlobal(_)
            | StatementKind::Variable(_)
            | StatementKind::Break(_)
            | StatementKind::Continue(_)
            | StatementKind::Using(_)
            | StatementKind::Empty => {}
        }
    }
}

fn collect_yield_values<'a>(statements: &'a [Statement], values: &mut Vec<&'a Expression>) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Expression(expression_statement) => {
                if let ExpressionKind::Yield(yield_expression) =
                    &expression_statement.expression.kind
                {
                    if let Some(argument) = &yield_expression.argument {
                        values.push(argument);
                    }
                }
            }
            StatementKind::Block(block) => collect_yield_values(&block.statements, values),
            StatementKind::If(if_statement) => {
                collect_yield_values(std::slice::from_ref(&if_statement.then_branch), values);
                if let Some(else_branch) = &if_statement.else_branch {
                    collect_yield_values(std::slice::from_ref(else_branch), values);
                }
            }
            StatementKind::While(while_statement) => {
                collect_yield_values(std::slice::from_ref(&while_statement.body), values)
            }
            StatementKind::DoWhile(do_while_statement) => {
                collect_yield_values(std::slice::from_ref(&do_while_statement.body), values)
            }
            StatementKind::For(for_statement) => {
                collect_yield_values(std::slice::from_ref(&for_statement.body), values)
            }
            StatementKind::ForIn(for_in_statement) => {
                collect_yield_values(std::slice::from_ref(&for_in_statement.body), values)
            }
            StatementKind::ForOf(for_of_statement) => {
                collect_yield_values(std::slice::from_ref(&for_of_statement.body), values)
            }
            StatementKind::Try(try_statement) => {
                collect_yield_values(&try_statement.body.statements, values);
                for catch_clause in &try_statement.catch_clauses {
                    collect_yield_values(&catch_clause.body.statements, values);
                }
                if let Some(finally_body) = &try_statement.finally_body {
                    collect_yield_values(&finally_body.statements, values);
                }
            }
            _ => {}
        }
    }
}

fn collect_return_values_from_statement<'a>(
    statement: &'a Statement,
    collected: &mut CollectedReturnValues<'a>,
) {
    match &statement.kind {
        StatementKind::Block(block) => {
            collect_return_values(&block.statements, false, collected);
        }
        StatementKind::If(if_statement) => {
            collect_return_values_from_statement(&if_statement.then_branch, collected);
            if let Some(else_branch) = &if_statement.else_branch {
                collect_return_values_from_statement(else_branch, collected);
            }
        }
        StatementKind::While(while_statement) => {
            collect_return_values_from_statement(&while_statement.body, collected);
        }
        StatementKind::DoWhile(do_while_statement) => {
            collect_return_values_from_statement(&do_while_statement.body, collected);
        }
        StatementKind::For(for_statement) => {
            collect_return_values_from_statement(&for_statement.body, collected);
        }
        StatementKind::ForIn(for_in_statement) => {
            collect_return_values_from_statement(&for_in_statement.body, collected);
        }
        StatementKind::ForOf(for_of_statement) => {
            collect_return_values_from_statement(&for_of_statement.body, collected);
        }
        StatementKind::Try(try_statement) => {
            collect_return_values(&try_statement.body.statements, false, collected);
            for catch_clause in &try_statement.catch_clauses {
                collect_return_values(&catch_clause.body.statements, false, collected);
            }
            if let Some(finally_body) = &try_statement.finally_body {
                collect_return_values(&finally_body.statements, false, collected);
            }
        }
        StatementKind::Return(return_statement) => {
            if let Some(argument) = &return_statement.argument {
                collected.values.push(argument);
            } else {
                collected.bare_return = true;
            }
        }
        StatementKind::Expression(expression_statement) => {
            if let ExpressionKind::Match(match_expression) = &expression_statement.expression.kind {
                for arm in &match_expression.arms {
                    if let MatchArmBody::Block(block) = &arm.body {
                        collect_return_values(&block.statements, false, collected);
                    }
                }
            }
        }
        StatementKind::Import(_)
        | StatementKind::Export(_)
        | StatementKind::Function(_)
        | StatementKind::Class(_)
        | StatementKind::Enum(_)
        | StatementKind::Interface(_)
        | StatementKind::TypeAlias(_)
        | StatementKind::Namespace(_)
        | StatementKind::Annotation(_)
        | StatementKind::Macro(_)
        | StatementKind::DeclareGlobal(_)
        | StatementKind::Variable(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Using(_)
        | StatementKind::Empty => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockFlow {
    Returns,
    FallsThrough,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OperatorTypeResolution {
    Known(usize),
    Unsupported,
    Unknown,
}

#[derive(Debug, Clone)]
enum CallInferenceFailure {
    Conflict {
        parameter: String,
        first: usize,
        second: usize,
    },
    Constraint {
        parameter: String,
        argument: usize,
        constraint: usize,
    },
    Argument {
        index: usize,
        expected: usize,
        actual: usize,
    },
    Unresolved {
        parameter: String,
    },
}

fn binary_operator_protocol(operator: BinaryOperator) -> Option<(&'static str, &'static str)> {
    let protocol = crate::operator::binary_protocol(operator)?;
    Some((protocol.name(), protocol.method_name()))
}

fn compound_assignment_binary_operator(operator: AssignmentOperator) -> Option<BinaryOperator> {
    Some(match operator {
        AssignmentOperator::Assign
        | AssignmentOperator::LogicalAndAssign
        | AssignmentOperator::LogicalOrAssign
        | AssignmentOperator::NullishAssign => return None,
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
        AssignmentOperator::UnsignedShiftRightAssign => BinaryOperator::UnsignedShiftRight,
    })
}

fn unary_operator_protocol(operator: UnaryOperator) -> (&'static str, &'static str) {
    let protocol = crate::operator::unary_protocol(operator);
    (protocol.name(), protocol.method_name())
}

fn return_type_requires_value(return_type: Option<&TypeNode>, is_async: bool) -> bool {
    let Some(return_type) = return_type else {
        return false;
    };
    if is_async {
        if let Some(success_type) = async_success_type(return_type) {
            return type_requires_value(success_type);
        }
    }
    type_requires_value(return_type)
}

fn async_success_type(type_node: &TypeNode) -> Option<&TypeNode> {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments }
            if matches!(name.name.as_str(), "Promise" | "Awaitable") =>
        {
            arguments.first()
        }
        TypeNodeKind::Parenthesized(inner) => async_success_type(inner),
        _ => None,
    }
}

fn function_type_signature(type_node: &TypeNode) -> Option<&TypeFunction> {
    match &type_node.kind {
        TypeNodeKind::Function(function) if !function.is_construct => Some(function),
        TypeNodeKind::Parenthesized(inner) => function_type_signature(inner),
        _ => None,
    }
}

fn type_requires_value(type_node: &TypeNode) -> bool {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. }
            if matches!(name.name.as_str(), "void" | "undefined" | "never") =>
        {
            false
        }
        TypeNodeKind::Parenthesized(inner) => type_requires_value(inner),
        _ => true,
    }
}

fn block_flow(statements: &[Statement], implicit_tail: bool) -> BlockFlow {
    let mut uncertain = false;
    for (index, statement) in statements.iter().enumerate() {
        let is_tail = implicit_tail
            && index + 1 == statements.len()
            && matches!(
                &statement.kind,
                StatementKind::Expression(ExpressionStatement {
                    has_semicolon: false,
                    ..
                })
            );
        match statement_flow(statement, is_tail) {
            BlockFlow::Returns => return BlockFlow::Returns,
            BlockFlow::FallsThrough => {}
            BlockFlow::Unknown => uncertain = true,
        }
    }
    if uncertain {
        BlockFlow::Unknown
    } else {
        BlockFlow::FallsThrough
    }
}

fn statement_flow(statement: &Statement, implicit_tail: bool) -> BlockFlow {
    match &statement.kind {
        StatementKind::Return(_) => BlockFlow::Returns,
        StatementKind::Block(block) => block_flow(&block.statements, false),
        StatementKind::If(if_statement) => {
            let Some(else_branch) = &if_statement.else_branch else {
                return BlockFlow::FallsThrough;
            };
            combine_flows(
                statement_flow(&if_statement.then_branch, false),
                statement_flow(else_branch, false),
            )
        }
        StatementKind::Try(try_statement) => {
            if let Some(finally_body) = &try_statement.finally_body {
                match block_flow(&finally_body.statements, false) {
                    BlockFlow::Returns => return BlockFlow::Returns,
                    BlockFlow::Unknown => return BlockFlow::Unknown,
                    BlockFlow::FallsThrough => {}
                }
            }

            let mut flow = block_flow(&try_statement.body.statements, false);
            for catch_clause in &try_statement.catch_clauses {
                flow = combine_flows(flow, block_flow(&catch_clause.body.statements, false));
            }
            flow
        }
        StatementKind::While(while_statement) => {
            if expression_is_literal_true(&while_statement.condition)
                && !statement_contains_current_loop_break(&while_statement.body)
            {
                BlockFlow::Returns
            } else {
                BlockFlow::FallsThrough
            }
        }
        StatementKind::DoWhile(do_while_statement) => {
            if expression_is_literal_true(&do_while_statement.condition)
                && !statement_contains_current_loop_break(&do_while_statement.body)
            {
                BlockFlow::Returns
            } else {
                BlockFlow::FallsThrough
            }
        }
        StatementKind::For(for_statement) => {
            let infinite = for_statement
                .condition
                .as_ref()
                .is_none_or(expression_is_literal_true);
            if infinite && !statement_contains_current_loop_break(&for_statement.body) {
                BlockFlow::Returns
            } else {
                BlockFlow::FallsThrough
            }
        }
        StatementKind::Expression(expression_statement) => {
            if implicit_tail && !expression_statement.has_semicolon {
                BlockFlow::Returns
            } else {
                match &expression_statement.expression.kind {
                    ExpressionKind::Match(match_expression) => {
                        match_expression_flow(match_expression)
                    }
                    _ => BlockFlow::FallsThrough,
                }
            }
        }
        StatementKind::Import(_)
        | StatementKind::Export(_)
        | StatementKind::Function(_)
        | StatementKind::Class(_)
        | StatementKind::Enum(_)
        | StatementKind::Interface(_)
        | StatementKind::TypeAlias(_)
        | StatementKind::Namespace(_)
        | StatementKind::Annotation(_)
        | StatementKind::Macro(_)
        | StatementKind::DeclareGlobal(_)
        | StatementKind::Variable(_)
        | StatementKind::ForIn(_)
        | StatementKind::ForOf(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Using(_)
        | StatementKind::Empty => BlockFlow::FallsThrough,
    }
}

fn match_expression_flow(match_expression: &MatchExpression) -> BlockFlow {
    if match_expression.arms.is_empty() {
        return BlockFlow::Unknown;
    }
    let mut all_return = true;
    for arm in &match_expression.arms {
        let flow = match &arm.body {
            MatchArmBody::Expression(_) => BlockFlow::FallsThrough,
            MatchArmBody::Block(block) => block_flow(&block.statements, false),
        };
        if flow != BlockFlow::Returns {
            all_return = false;
        }
        if matches!(flow, BlockFlow::Unknown) {
            return BlockFlow::Unknown;
        }
    }
    if all_return {
        BlockFlow::Returns
    } else {
        BlockFlow::FallsThrough
    }
}

fn combine_flows(left: BlockFlow, right: BlockFlow) -> BlockFlow {
    match (left, right) {
        (BlockFlow::Returns, BlockFlow::Returns) => BlockFlow::Returns,
        (BlockFlow::Unknown, _) | (_, BlockFlow::Unknown) => BlockFlow::Unknown,
        _ => BlockFlow::FallsThrough,
    }
}

fn expression_is_literal_true(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::BooleanLiteral(true) => true,
        ExpressionKind::Parenthesized(inner) => expression_is_literal_true(inner),
        _ => false,
    }
}

fn statement_contains_current_loop_break(statement: &Statement) -> bool {
    match &statement.kind {
        StatementKind::Break(_) => true,
        StatementKind::Block(block) => block
            .statements
            .iter()
            .any(statement_contains_current_loop_break),
        StatementKind::If(if_statement) => {
            statement_contains_current_loop_break(&if_statement.then_branch)
                || if_statement
                    .else_branch
                    .as_deref()
                    .is_some_and(statement_contains_current_loop_break)
        }
        StatementKind::Try(try_statement) => {
            try_statement
                .body
                .statements
                .iter()
                .any(statement_contains_current_loop_break)
                || try_statement.catch_clauses.iter().any(|clause| {
                    clause
                        .body
                        .statements
                        .iter()
                        .any(statement_contains_current_loop_break)
                })
                || try_statement.finally_body.as_ref().is_some_and(|body| {
                    body.statements
                        .iter()
                        .any(statement_contains_current_loop_break)
                })
        }
        _ => false,
    }
}

fn is_reference_type(static_type: &StaticType) -> bool {
    matches!(
        static_type,
        StaticType::Object
            | StaticType::Function { .. }
            | StaticType::Tuple(_)
            | StaticType::ReadonlyTuple(_)
            | StaticType::Array(_)
            | StaticType::ReadonlyArray(_)
            | StaticType::Promise { .. }
            | StaticType::Class(_)
            | StaticType::GenericClass { .. }
            | StaticType::Interface(_)
            | StaticType::GenericInterface { .. }
    )
}

fn static_function_maximum_arity(signature: &StaticFunctionSignature) -> Option<usize> {
    if signature
        .parameters
        .last()
        .is_some_and(|parameter| parameter.is_rest)
    {
        None
    } else {
        Some(signature.parameters.len())
    }
}

fn is_standard_class(name: &str) -> bool {
    stdlib::is_constructor(name)
}

fn type_parameter_arity(type_parameters: &[TypeParameter]) -> TypeArity {
    let required = type_parameters
        .iter()
        .position(|parameter| parameter.default.is_some())
        .unwrap_or(type_parameters.len());
    TypeArity {
        required,
        total: type_parameters.len(),
    }
}

fn pattern_is_irrefutable(pattern: &Pattern) -> bool {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Hole | PatternKind::Binding(_) => true,
        PatternKind::Rest(inner) => pattern_is_irrefutable(inner),
        PatternKind::Or(alternatives) => alternatives.iter().any(pattern_is_irrefutable),
        _ => false,
    }
}

fn payload_combinations(domains: &[PayloadDomain]) -> Vec<Vec<String>> {
    let mut combinations = vec![Vec::new()];
    for domain in domains {
        let values = match domain {
            PayloadDomain::Boolean => vec!["true".to_owned(), "false".to_owned()],
            PayloadDomain::Enum { members } => {
                let mut members = members.iter().cloned().collect::<Vec<_>>();
                members.sort();
                members
            }
            PayloadDomain::Tuple(domains) => domains
                .iter()
                .map(|domain| payload_combinations(std::slice::from_ref(domain)))
                .try_fold(vec![Vec::new()], |combinations, values| {
                    Some(
                        combinations
                            .into_iter()
                            .flat_map(|combination| {
                                values.iter().map(move |value| {
                                    let mut combination = combination.clone();
                                    combination.extend(value.clone());
                                    combination
                                })
                            })
                            .collect::<Vec<_>>(),
                    )
                })
                .unwrap_or_default()
                .into_iter()
                .map(|combination| combination.join(","))
                .collect(),
        };
        let mut next = Vec::new();
        for combination in &combinations {
            for value in &values {
                let mut combination = combination.clone();
                combination.push(value.clone());
                next.push(combination);
            }
        }
        combinations = next;
    }
    combinations
}

fn collect_enum_payload_signatures(
    pattern: &Pattern,
    enum_name: &str,
    member: &str,
    signatures: &mut Vec<Vec<String>>,
) {
    if let PatternKind::Or(alternatives) = &pattern.kind {
        for alternative in alternatives {
            collect_enum_payload_signatures(alternative, enum_name, member, signatures);
        }
        return;
    }
    let PatternKind::Enum {
        name,
        member: pattern_member,
        payload,
    } = &pattern.kind
    else {
        return;
    };
    if entity_name_key(name) != enum_name || pattern_member.name != member {
        return;
    }
    let Some(payload) = payload else {
        signatures.push(Vec::new());
        return;
    };
    let mut combinations = vec![Vec::new()];
    for element in payload {
        let Some(options) = payload_pattern_keys(element) else {
            return;
        };
        let mut next = Vec::new();
        for combination in &combinations {
            for option in &options {
                let mut combination = combination.clone();
                combination.extend(option.clone());
                next.push(combination);
            }
        }
        combinations = next;
    }
    signatures.extend(combinations);
}

fn payload_pattern_keys(pattern: &Pattern) -> Option<Vec<Vec<String>>> {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Hole | PatternKind::Binding(_) => {
            Some(vec![vec!["*".to_owned()]])
        }
        PatternKind::Rest(inner) => payload_pattern_keys(inner),
        PatternKind::Literal(PatternLiteral::Boolean(value)) => Some(vec![vec![value.to_string()]]),
        PatternKind::Enum { member, .. } => Some(vec![vec![member.name.clone()]]),
        PatternKind::Or(alternatives) => {
            let mut options = Vec::new();
            for alternative in alternatives {
                options.extend(payload_pattern_keys(alternative)?);
            }
            Some(options)
        }
        PatternKind::Type { type_node, .. } => match &type_node.kind {
            TypeNodeKind::Wildcard => Some(vec![vec!["*".to_owned()]]),
            TypeNodeKind::Named { name, .. } if name.name == "Boolean" => {
                Some(vec![vec!["*".to_owned()]])
            }
            _ => None,
        },
        PatternKind::Array(array) => {
            let mut combinations = vec![Vec::new()];
            for element in &array.elements {
                if matches!(element.kind, PatternKind::Rest(_)) {
                    continue;
                }
                let options = payload_pattern_keys(element)?;
                let mut next = Vec::new();
                for combination in &combinations {
                    for option in &options {
                        let mut combination = combination.clone();
                        combination.extend(option.clone());
                        next.push(combination);
                    }
                }
                combinations = next;
            }
            Some(combinations)
        }
        PatternKind::Literal(_) | PatternKind::SpecialConstant(_) => None,
    }
}

fn match_domain_combinations(domain: &MatchDomain) -> Option<Vec<Vec<String>>> {
    match domain {
        MatchDomain::Boolean => Some(vec![vec!["true".to_owned()], vec!["false".to_owned()]]),
        MatchDomain::Empty => Some(vec![Vec::new()]),
        MatchDomain::Enum { members, .. } => {
            Some(members.iter().map(|member| vec![member.clone()]).collect())
        }
        MatchDomain::Tuple { elements, .. } => elements
            .iter()
            .map(match_domain_combinations)
            .try_fold(vec![Vec::new()], |combinations, values| {
                let values = values?;
                Some(
                    combinations
                        .into_iter()
                        .flat_map(|combination| {
                            values.iter().map(move |value| {
                                let mut combination = combination.clone();
                                combination.extend(value.clone());
                                combination
                            })
                        })
                        .collect::<Vec<_>>(),
                )
            }),
        MatchDomain::Open { .. } => None,
    }
}

fn pattern_combinations(pattern: &Pattern) -> Option<Vec<Vec<String>>> {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Hole | PatternKind::Binding(_) => {
            Some(vec![vec!["*".to_owned()]])
        }
        PatternKind::Rest(inner) => pattern_combinations(inner),
        PatternKind::Literal(PatternLiteral::Boolean(value)) => Some(vec![vec![value.to_string()]]),
        PatternKind::Enum { member, .. } => Some(vec![vec![member.name.clone()]]),
        PatternKind::Or(alternatives) => alternatives
            .iter()
            .map(pattern_combinations)
            .collect::<Option<Vec<_>>>()
            .map(|combinations| combinations.into_iter().flatten().collect()),
        PatternKind::Type { type_node, .. } => match &type_node.kind {
            TypeNodeKind::Wildcard => Some(vec![vec!["*".to_owned()]]),
            TypeNodeKind::Named { name, .. } if name.name == "Boolean" => {
                Some(vec![vec!["*".to_owned()]])
            }
            _ => None,
        },
        PatternKind::Array(array) => array
            .elements
            .iter()
            .filter(|element| !matches!(element.kind, PatternKind::Rest(_)))
            .map(pattern_combinations)
            .try_fold(vec![Vec::new()], |combinations, values| {
                let values = values?;
                Some(
                    combinations
                        .into_iter()
                        .flat_map(|combination| {
                            values.iter().map(move |value| {
                                let mut combination = combination.clone();
                                combination.extend(value.clone());
                                combination
                            })
                        })
                        .collect::<Vec<_>>(),
                )
            }),
        PatternKind::Literal(_) | PatternKind::SpecialConstant(_) => None,
    }
}

fn collect_runtime_pattern_coverage(
    pattern: &Pattern,
    domain: &MatchDomain,
    covered: &mut HashSet<String>,
    catch_all: &mut bool,
    uncertain: &mut bool,
) {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Binding(_) => *catch_all = true,
        PatternKind::Literal(PatternLiteral::Boolean(value)) => {
            if matches!(domain, MatchDomain::Boolean) {
                covered.insert(value.to_string());
            } else {
                *uncertain = true;
            }
        }
        PatternKind::Enum {
            name,
            member,
            payload,
        } => {
            let owner = entity_name_key(name);
            match domain {
                MatchDomain::Enum {
                    name: expected,
                    members,
                } if owner == *expected && members.contains(&member.name) => {
                    if payload
                        .as_ref()
                        .is_none_or(|payload| payload.iter().all(pattern_is_irrefutable))
                    {
                        covered.insert(member.name.clone());
                    }
                }
                _ => *uncertain = true,
            }
        }
        PatternKind::Type { type_node, .. } => match &type_node.kind {
            TypeNodeKind::Wildcard => *catch_all = true,
            TypeNodeKind::Named { name, .. } => match domain {
                MatchDomain::Boolean if name.name == "Boolean" => *catch_all = true,
                MatchDomain::Enum { name: expected, .. } if &name.name == expected => {
                    *catch_all = true
                }
                _ => *uncertain = true,
            },
            TypeNodeKind::Qualified { name, .. } => {
                let path = entity_name_key(name);
                match domain {
                    MatchDomain::Enum {
                        name: expected,
                        members,
                    } if path == *expected => *catch_all = true,
                    MatchDomain::Enum {
                        name: expected,
                        members,
                    } if members
                        .iter()
                        .any(|member| path == format!("{expected}.{member}")) =>
                    {
                        let member = path.rsplit('.').next().unwrap_or(path.as_str());
                        covered.insert(member.to_owned());
                    }
                    _ => *uncertain = true,
                }
            }
            TypeNodeKind::Parenthesized(inner) => {
                collect_runtime_type_pattern_coverage(inner, domain, covered, catch_all, uncertain);
            }
            _ => *uncertain = true,
        },
        PatternKind::Or(alternatives) => {
            for alternative in alternatives {
                collect_runtime_pattern_coverage(
                    alternative,
                    domain,
                    covered,
                    catch_all,
                    uncertain,
                );
            }
        }
        PatternKind::Literal(_)
        | PatternKind::SpecialConstant(_)
        | PatternKind::Hole
        | PatternKind::Rest(_) => *uncertain = true,
        PatternKind::Array(array) => {
            let MatchDomain::Tuple { elements, .. } = domain else {
                *uncertain = true;
                return;
            };
            if array.elements.len() != elements.len() {
                *uncertain = true;
                return;
            }
            if array
                .elements
                .iter()
                .any(|element| !pattern_is_irrefutable(element))
            {
                *uncertain = true;
            }
            if elements
                .iter()
                .any(|element| matches!(element, MatchDomain::Open { .. }))
            {
                *catch_all = true;
            }
        }
    }
}

fn structured_match_domain_size(domain: &MatchDomain) -> Option<usize> {
    match domain {
        MatchDomain::Boolean => Some(2),
        MatchDomain::Empty => Some(0),
        MatchDomain::Enum { members, .. } => Some(members.len()),
        MatchDomain::Tuple { elements, .. } => {
            elements.iter().try_fold(1usize, |total, element| {
                total.checked_mul(structured_match_domain_size(element)?)
            })
        }
        MatchDomain::Open { .. } => None,
    }
}

fn collect_runtime_type_pattern_coverage(
    type_node: &TypeNode,
    domain: &MatchDomain,
    covered: &mut HashSet<String>,
    catch_all: &mut bool,
    uncertain: &mut bool,
) {
    match &type_node.kind {
        TypeNodeKind::Wildcard => *catch_all = true,
        TypeNodeKind::Named { name, .. } => match domain {
            MatchDomain::Boolean if name.name == "Boolean" => *catch_all = true,
            MatchDomain::Enum { name: expected, .. } if &name.name == expected => *catch_all = true,
            _ => *uncertain = true,
        },
        TypeNodeKind::Qualified { name, .. } => {
            let path = entity_name_key(name);
            match domain {
                MatchDomain::Enum {
                    name: expected,
                    members,
                } if path == *expected => *catch_all = true,
                MatchDomain::Enum {
                    name: expected,
                    members,
                } if members
                    .iter()
                    .any(|member| path == format!("{expected}.{member}")) =>
                {
                    let member = path.rsplit('.').next().unwrap_or(path.as_str());
                    covered.insert(member.to_owned());
                }
                _ => *uncertain = true,
            }
        }
        TypeNodeKind::Parenthesized(inner) => {
            collect_runtime_type_pattern_coverage(inner, domain, covered, catch_all, uncertain);
        }
        _ => *uncertain = true,
    }
}

fn collect_type_pattern_coverage(
    type_node: &TypeNode,
    domain: &MatchDomain,
    covered: &mut HashSet<String>,
    catch_all: &mut bool,
    uncertain: &mut bool,
) {
    match &type_node.kind {
        TypeNodeKind::Wildcard => *catch_all = true,
        TypeNodeKind::Infer { .. } => {
            if matches!(domain, MatchDomain::Open { .. }) {
                *uncertain = true;
            } else {
                *catch_all = true;
            }
        }
        TypeNodeKind::Literal(TypeLiteral::Boolean(value)) => {
            if matches!(domain, MatchDomain::Boolean) {
                covered.insert(value.to_string());
            } else {
                *uncertain = true;
            }
        }
        TypeNodeKind::Named { name, .. } => match domain {
            MatchDomain::Boolean if name.name == "Boolean" => *catch_all = true,
            MatchDomain::Enum { name: expected, .. } if &name.name == expected => *catch_all = true,
            _ => *uncertain = true,
        },
        TypeNodeKind::Qualified { name, .. } => {
            let owner = name.segments.first().map(|segment| segment.name.as_str());
            let member = name.segments.last().map(|segment| segment.name.as_str());
            match (domain, owner, member) {
                (
                    MatchDomain::Enum {
                        name: expected,
                        members,
                    },
                    Some(owner),
                    Some(member),
                ) if owner == expected && members.contains(member) => {
                    covered.insert(member.to_owned());
                }
                _ => *uncertain = true,
            }
        }
        TypeNodeKind::Parenthesized(inner) => {
            collect_type_pattern_coverage(inner, domain, covered, catch_all, uncertain);
        }
        _ => *uncertain = true,
    }
}

fn inferred_type_names(type_node: &TypeNode) -> HashSet<String> {
    let mut names = HashSet::new();
    collect_inferred_type_names(type_node, &mut names);
    names
}

fn type_node_contains_infer(type_node: &TypeNode) -> bool {
    !inferred_type_names(type_node).is_empty()
}

fn merge_infer_bindings(
    bindings: &mut HashMap<String, usize>,
    incoming: HashMap<String, usize>,
) -> Option<()> {
    for (name, type_id) in incoming {
        if let Some(existing) = bindings.get(&name) {
            if *existing != type_id {
                return None;
            }
        } else {
            bindings.insert(name, type_id);
        }
    }
    Some(())
}

fn merge_match_value_info(target: &mut MatchValueInfo, incoming: MatchValueInfo) -> bool {
    let complete = incoming.exits || (!incoming.values.is_empty() && !incoming.missing);
    target.exits |= incoming.exits;
    target.values.extend(incoming.values);
    target.missing |= incoming.missing;
    target.unknown |= incoming.unknown;
    if target.missing_span.is_none() {
        target.missing_span = incoming.missing_span;
    }
    complete
}

fn match_pattern_binds_name(pattern: &Pattern, name: &str) -> bool {
    match &pattern.kind {
        PatternKind::Binding(identifier)
        | PatternKind::Type {
            binding: Some(identifier),
            ..
        } => identifier.name == name,
        PatternKind::Or(alternatives)
        | PatternKind::Array(ArrayPattern {
            elements: alternatives,
            ..
        }) => alternatives
            .iter()
            .any(|alternative| match_pattern_binds_name(alternative, name)),
        PatternKind::Enum { payload, .. } => payload.as_ref().is_some_and(|payload| {
            payload
                .iter()
                .any(|element| match_pattern_binds_name(element, name))
        }),
        PatternKind::Rest(inner) => match_pattern_binds_name(inner, name),
        PatternKind::Wildcard
        | PatternKind::Hole
        | PatternKind::Literal(_)
        | PatternKind::SpecialConstant(_)
        | PatternKind::Type { binding: None, .. } => false,
    }
}

fn match_pattern_binding_names(pattern: &Pattern) -> Vec<&str> {
    let mut names = Vec::new();
    collect_match_pattern_binding_names(pattern, &mut names);
    names
}

fn collect_match_pattern_binding_names<'a>(pattern: &'a Pattern, names: &mut Vec<&'a str>) {
    match &pattern.kind {
        PatternKind::Binding(identifier)
        | PatternKind::Type {
            binding: Some(identifier),
            ..
        } => {
            if !names.contains(&identifier.name.as_str()) {
                names.push(identifier.name.as_str());
            }
        }
        PatternKind::Or(alternatives)
        | PatternKind::Array(ArrayPattern {
            elements: alternatives,
            ..
        }) => {
            for alternative in alternatives {
                collect_match_pattern_binding_names(alternative, names);
            }
        }
        PatternKind::Enum { payload, .. } => {
            if let Some(payload) = payload {
                for element in payload {
                    collect_match_pattern_binding_names(element, names);
                }
            }
        }
        PatternKind::Rest(inner) => collect_match_pattern_binding_names(inner, names),
        PatternKind::Wildcard
        | PatternKind::Hole
        | PatternKind::Literal(_)
        | PatternKind::SpecialConstant(_)
        | PatternKind::Type { binding: None, .. } => {}
    }
}

fn collect_inferred_type_names(type_node: &TypeNode, names: &mut HashSet<String>) {
    match &type_node.kind {
        TypeNodeKind::Infer { name, .. } => {
            names.insert(name.name.clone());
        }
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            for argument in arguments {
                collect_inferred_type_names(argument, names);
            }
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => collect_inferred_type_names(inner, names),
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => {
            collect_inferred_type_names(object_type, names);
            collect_inferred_type_names(index_type, names);
        }
        TypeNodeKind::Tuple(elements) => {
            for element in elements {
                collect_inferred_type_names(element, names);
            }
        }
        TypeNodeKind::NamedTupleElement { type_node, .. } => {
            collect_inferred_type_names(type_node, names);
        }
        TypeNodeKind::Function(function) => {
            for parameter in &function.parameters {
                collect_inferred_type_names(&parameter.type_node, names);
            }
            collect_inferred_type_names(&function.type_node, names);
        }
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => {
            collect_inferred_type_names(check_type, names);
            collect_inferred_type_names(extends_type, names);
            collect_inferred_type_names(true_type, names);
            collect_inferred_type_names(false_type, names);
        }
        TypeNodeKind::Comparison { left, right, .. } => {
            collect_inferred_type_names(left, names);
            collect_inferred_type_names(right, names);
        }
        TypeNodeKind::Object(object) => {
            for member in &object.members {
                match &member.kind {
                    TypeMemberKind::Property(property) => {
                        collect_inferred_type_names(&property.type_node, names);
                    }
                    TypeMemberKind::Method(method)
                    | TypeMemberKind::Getter(method)
                    | TypeMemberKind::Setter(method) => {
                        for parameter in &method.parameters {
                            collect_inferred_type_names(&parameter.type_node, names);
                        }
                        if let Some(return_type) = &method.return_type {
                            collect_inferred_type_names(return_type, names);
                        }
                    }
                    TypeMemberKind::CallSignature(signature)
                    | TypeMemberKind::ConstructSignature(signature) => {
                        for parameter in &signature.parameters {
                            collect_inferred_type_names(&parameter.type_node, names);
                        }
                        collect_inferred_type_names(&signature.type_node, names);
                    }
                    TypeMemberKind::IndexSignature(signature) => {
                        collect_inferred_type_names(&signature.parameter_type, names);
                        collect_inferred_type_names(&signature.type_node, names);
                    }
                }
            }
        }
        TypeNodeKind::Mapped(mapped) => {
            collect_inferred_type_names(&mapped.constraint, names);
            if let Some(name_type) = &mapped.name_type {
                collect_inferred_type_names(name_type, names);
            }
            collect_inferred_type_names(&mapped.value_type, names);
        }
        TypeNodeKind::TemplateLiteral(template) => {
            for type_node in &template.types {
                collect_inferred_type_names(type_node, names);
            }
        }
        TypeNodeKind::Match(match_expression) => {
            collect_inferred_type_names(&match_expression.subject, names);
            for arm in &match_expression.arms {
                collect_inferred_type_names(&arm.pattern, names);
                if let Some(guard) = &arm.guard {
                    collect_inferred_type_names(guard, names);
                }
                match &arm.body {
                    TypeMatchArmBody::Type(type_node) => {
                        collect_inferred_type_names(type_node, names);
                    }
                    TypeMatchArmBody::Block(block) => {
                        for statement in &block.statements {
                            let type_node = match statement {
                                TypeMatchBlockStatement::Yield { type_node, .. }
                                | TypeMatchBlockStatement::Return { type_node, .. }
                                | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                    type_node
                                }
                            };
                            collect_inferred_type_names(type_node, names);
                        }
                    }
                }
            }
        }
        TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => {}
    }
}

fn tuple_has_static_length(elements: &[TypeNode]) -> bool {
    elements.iter().all(|element| {
        !matches!(
            element.kind,
            TypeNodeKind::Rest(_)
                | TypeNodeKind::Optional(_)
                | TypeNodeKind::NamedTupleElement { optional: true, .. }
        )
    })
}

fn type_node_type_name(type_node: &TypeNode) -> Option<String> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.clone()),
        TypeNodeKind::Qualified { name, .. } => Some(
            name.segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join("."),
        ),
        TypeNodeKind::Parenthesized(inner) => type_node_type_name(inner),
        _ => None,
    }
}

fn type_node_arguments(type_node: &TypeNode) -> &[TypeNode] {
    match &type_node.kind {
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            arguments
        }
        TypeNodeKind::Parenthesized(inner) => type_node_arguments(inner),
        _ => &[],
    }
}

fn substitute_transparent_constraint(
    type_node: &TypeNode,
    substitutions: &HashMap<String, TypeNode>,
) -> TypeNode {
    if let TypeNodeKind::Named { name, arguments } = &type_node.kind {
        if arguments.is_empty() {
            if let Some(replacement) = substitutions.get(&name.name) {
                return replacement.clone();
            }
        }
    }

    let mut substituted = type_node.clone();
    match &mut substituted.kind {
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            for argument in arguments {
                *argument = substitute_transparent_constraint(argument, substitutions);
            }
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => {
            **inner = substitute_transparent_constraint(inner, substitutions);
        }
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => {
            **object_type = substitute_transparent_constraint(object_type, substitutions);
            **index_type = substitute_transparent_constraint(index_type, substitutions);
        }
        TypeNodeKind::Tuple(elements) => {
            for element in elements {
                *element = substitute_transparent_constraint(element, substitutions);
            }
        }
        TypeNodeKind::NamedTupleElement { type_node, .. } => {
            **type_node = substitute_transparent_constraint(type_node, substitutions);
        }
        _ => {}
    }
    substituted
}

fn substitute_type_node(
    type_node: &TypeNode,
    substitutions: &HashMap<String, TypeNode>,
) -> TypeNode {
    if let TypeNodeKind::Named { name, arguments } = &type_node.kind {
        if arguments.is_empty() {
            if let Some(replacement) = substitutions.get(&name.name) {
                return replacement.clone();
            }
        }
    }

    let mut substituted = type_node.clone();
    match &mut substituted.kind {
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            for argument in arguments {
                *argument = substitute_type_node(argument, substitutions);
            }
        }
        TypeNodeKind::Infer { constraint, .. } => {
            if let Some(constraint) = constraint {
                **constraint = substitute_type_node(constraint, substitutions);
            }
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => {
            **inner = substitute_type_node(inner, substitutions);
        }
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => {
            **object_type = substitute_type_node(object_type, substitutions);
            **index_type = substitute_type_node(index_type, substitutions);
        }
        TypeNodeKind::Tuple(elements) => {
            for element in elements {
                *element = substitute_type_node(element, substitutions);
            }
        }
        TypeNodeKind::NamedTupleElement { type_node, .. } => {
            **type_node = substitute_type_node(type_node, substitutions);
        }
        TypeNodeKind::Function(function) => {
            for parameter in &mut function.parameters {
                parameter.type_node = substitute_type_node(&parameter.type_node, substitutions);
            }
            *function.type_node = substitute_type_node(&function.type_node, substitutions);
        }
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => {
            **check_type = substitute_type_node(check_type, substitutions);
            **extends_type = substitute_type_node(extends_type, substitutions);
            **true_type = substitute_type_node(true_type, substitutions);
            **false_type = substitute_type_node(false_type, substitutions);
        }
        TypeNodeKind::Comparison { left, right, .. } => {
            **left = substitute_type_node(left, substitutions);
            **right = substitute_type_node(right, substitutions);
        }
        TypeNodeKind::Object(object) => {
            for member in &mut object.members {
                match &mut member.kind {
                    TypeMemberKind::Property(property) => {
                        property.type_node =
                            substitute_type_node(&property.type_node, substitutions);
                    }
                    TypeMemberKind::Method(method)
                    | TypeMemberKind::Getter(method)
                    | TypeMemberKind::Setter(method) => {
                        for parameter in &mut method.parameters {
                            parameter.type_node =
                                substitute_type_node(&parameter.type_node, substitutions);
                        }
                        if let Some(return_type) = &mut method.return_type {
                            *return_type = substitute_type_node(return_type, substitutions);
                        }
                    }
                    TypeMemberKind::CallSignature(signature)
                    | TypeMemberKind::ConstructSignature(signature) => {
                        for parameter in &mut signature.parameters {
                            parameter.type_node =
                                substitute_type_node(&parameter.type_node, substitutions);
                        }
                        *signature.type_node =
                            substitute_type_node(&signature.type_node, substitutions);
                    }
                    TypeMemberKind::IndexSignature(signature) => {
                        signature.parameter_type =
                            substitute_type_node(&signature.parameter_type, substitutions);
                        signature.type_node =
                            substitute_type_node(&signature.type_node, substitutions);
                    }
                }
            }
        }
        TypeNodeKind::Mapped(mapped) => {
            *mapped.constraint = substitute_type_node(&mapped.constraint, substitutions);
            if let Some(name_type) = &mut mapped.name_type {
                **name_type = substitute_type_node(name_type, substitutions);
            }
            *mapped.value_type = substitute_type_node(&mapped.value_type, substitutions);
        }
        TypeNodeKind::TemplateLiteral(template) => {
            for type_node in &mut template.types {
                *type_node = substitute_type_node(type_node, substitutions);
            }
        }
        TypeNodeKind::Match(match_expression) => {
            *match_expression.subject =
                substitute_type_node(&match_expression.subject, substitutions);
            for arm in &mut match_expression.arms {
                arm.pattern = substitute_type_node(&arm.pattern, substitutions);
                if let Some(guard) = &mut arm.guard {
                    *guard = substitute_type_node(guard, substitutions);
                }
                match &mut arm.body {
                    TypeMatchArmBody::Type(type_node) => {
                        *type_node = substitute_type_node(type_node, substitutions);
                    }
                    TypeMatchArmBody::Block(block) => {
                        for statement in &mut block.statements {
                            let type_node = match statement {
                                TypeMatchBlockStatement::Yield { type_node, .. }
                                | TypeMatchBlockStatement::Return { type_node, .. }
                                | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                    type_node
                                }
                            };
                            *type_node = substitute_type_node(type_node, substitutions);
                        }
                    }
                }
            }
        }
        TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => {}
    }
    substituted
}

fn type_node_has_unresolved_parameter(
    type_node: &TypeNode,
    parameters: &[TypeParameter],
    substitutions: &HashMap<String, usize>,
) -> bool {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => {
            (parameters
                .iter()
                .any(|parameter| parameter.name.name == name.name)
                && !substitutions.contains_key(&name.name))
                || arguments.iter().any(|argument| {
                    type_node_has_unresolved_parameter(argument, parameters, substitutions)
                })
        }
        TypeNodeKind::Qualified { arguments, .. } => arguments.iter().any(|argument| {
            type_node_has_unresolved_parameter(argument, parameters, substitutions)
        }),
        TypeNodeKind::Infer { constraint, .. } => constraint.as_ref().is_some_and(|constraint| {
            type_node_has_unresolved_parameter(constraint, parameters, substitutions)
        }),
        TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => false,
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => {
            type_node_has_unresolved_parameter(inner, parameters, substitutions)
        }
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => {
            type_node_has_unresolved_parameter(object_type, parameters, substitutions)
                || type_node_has_unresolved_parameter(index_type, parameters, substitutions)
        }
        TypeNodeKind::Tuple(elements) => elements
            .iter()
            .any(|element| type_node_has_unresolved_parameter(element, parameters, substitutions)),
        TypeNodeKind::NamedTupleElement { type_node, .. } => {
            type_node_has_unresolved_parameter(type_node, parameters, substitutions)
        }
        TypeNodeKind::Function(function) => {
            function.parameters.iter().any(|parameter| {
                type_node_has_unresolved_parameter(&parameter.type_node, parameters, substitutions)
            }) || type_node_has_unresolved_parameter(&function.type_node, parameters, substitutions)
        }
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => {
            type_node_has_unresolved_parameter(check_type, parameters, substitutions)
                || type_node_has_unresolved_parameter(extends_type, parameters, substitutions)
                || type_node_has_unresolved_parameter(true_type, parameters, substitutions)
                || type_node_has_unresolved_parameter(false_type, parameters, substitutions)
        }
        TypeNodeKind::Comparison { left, right, .. } => {
            type_node_has_unresolved_parameter(left, parameters, substitutions)
                || type_node_has_unresolved_parameter(right, parameters, substitutions)
        }
        TypeNodeKind::Object(object) => object.members.iter().any(|member| match &member.kind {
            TypeMemberKind::Property(property) => {
                type_node_has_unresolved_parameter(&property.type_node, parameters, substitutions)
            }
            TypeMemberKind::Method(method)
            | TypeMemberKind::Getter(method)
            | TypeMemberKind::Setter(method) => {
                method.parameters.iter().any(|parameter| {
                    type_node_has_unresolved_parameter(
                        &parameter.type_node,
                        parameters,
                        substitutions,
                    )
                }) || method.return_type.as_ref().is_some_and(|return_type| {
                    type_node_has_unresolved_parameter(return_type, parameters, substitutions)
                })
            }
            TypeMemberKind::CallSignature(signature)
            | TypeMemberKind::ConstructSignature(signature) => {
                signature.parameters.iter().any(|parameter| {
                    type_node_has_unresolved_parameter(
                        &parameter.type_node,
                        parameters,
                        substitutions,
                    )
                }) || type_node_has_unresolved_parameter(
                    &signature.type_node,
                    parameters,
                    substitutions,
                )
            }
            TypeMemberKind::IndexSignature(signature) => {
                type_node_has_unresolved_parameter(
                    &signature.parameter_type,
                    parameters,
                    substitutions,
                ) || type_node_has_unresolved_parameter(
                    &signature.type_node,
                    parameters,
                    substitutions,
                )
            }
        }),
        TypeNodeKind::Mapped(mapped) => {
            type_node_has_unresolved_parameter(&mapped.constraint, parameters, substitutions)
                || mapped.name_type.as_ref().is_some_and(|name_type| {
                    type_node_has_unresolved_parameter(name_type, parameters, substitutions)
                })
                || type_node_has_unresolved_parameter(&mapped.value_type, parameters, substitutions)
        }
        TypeNodeKind::TemplateLiteral(template) => template.types.iter().any(|type_node| {
            type_node_has_unresolved_parameter(type_node, parameters, substitutions)
        }),
        TypeNodeKind::Match(match_expression) => {
            type_node_has_unresolved_parameter(&match_expression.subject, parameters, substitutions)
                || match_expression.arms.iter().any(|arm| {
                    type_node_has_unresolved_parameter(&arm.pattern, parameters, substitutions)
                        || arm.guard.as_ref().is_some_and(|guard| {
                            type_node_has_unresolved_parameter(guard, parameters, substitutions)
                        })
                        || match &arm.body {
                            TypeMatchArmBody::Type(type_node) => {
                                type_node_has_unresolved_parameter(
                                    type_node,
                                    parameters,
                                    substitutions,
                                )
                            }
                            TypeMatchArmBody::Block(block) => {
                                block.statements.iter().any(|statement| {
                                    let type_node = match statement {
                                        TypeMatchBlockStatement::Yield { type_node, .. }
                                        | TypeMatchBlockStatement::Return { type_node, .. }
                                        | TypeMatchBlockStatement::Expression {
                                            type_node, ..
                                        } => type_node,
                                    };
                                    type_node_has_unresolved_parameter(
                                        type_node,
                                        parameters,
                                        substitutions,
                                    )
                                })
                            }
                        }
                })
        }
    }
}

fn type_node_label(type_node: &TypeNode) -> String {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => {
            if arguments.is_empty() {
                name.name.clone()
            } else {
                format!(
                    "{}<{}>",
                    name.name,
                    arguments
                        .iter()
                        .map(type_node_label)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeNodeKind::Qualified { name, arguments } => {
            let name = entity_name_key(name);
            if arguments.is_empty() {
                name
            } else {
                format!(
                    "{name}<{}>",
                    arguments
                        .iter()
                        .map(type_node_label)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeNodeKind::Array(inner) => format!("{}[]", type_node_label(inner)),
        TypeNodeKind::Readonly(inner) => format!("readonly {}", type_node_label(inner)),
        TypeNodeKind::Optional(inner) => format!("{}?", type_node_label(inner)),
        TypeNodeKind::Tuple(elements) => format!(
            "[{}]",
            elements
                .iter()
                .map(type_node_label)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TypeNodeKind::Parenthesized(inner) => type_node_label(inner),
        _ => type_key(type_node),
    }
}

fn required_callable_parameter_count(contract: &CallableContract) -> usize {
    contract
        .parameters
        .iter()
        .take_while(|parameter| !parameter.optional && !parameter.is_rest)
        .count()
}

fn maximum_callable_parameter_count(contract: &CallableContract) -> Option<usize> {
    contract
        .parameters
        .last()
        .is_some_and(|parameter| parameter.is_rest)
        .then_some(usize::MAX)
        .map_or(Some(contract.parameters.len()), |_| None)
}

fn callable_parameter_for_argument(
    parameters: &[ParameterContract],
    index: usize,
) -> Option<&ParameterContract> {
    parameters
        .get(index)
        .or_else(|| parameters.last().filter(|parameter| parameter.is_rest))
}

fn rest_element_type_node(type_node: &TypeNode) -> Option<&TypeNode> {
    match &type_node.kind {
        TypeNodeKind::Array(inner) => Some(inner),
        TypeNodeKind::Named { name, arguments }
            if matches!(name.name.as_str(), "Array" | "ReadonlyArray") && arguments.len() == 1 =>
        {
            arguments.first()
        }
        TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) => {
            rest_element_type_node(inner)
        }
        _ => None,
    }
}

fn sequence_index_literal(expression: &Expression) -> Option<Option<i128>> {
    match &expression.kind {
        ExpressionKind::NumberLiteral(text) => Some(literal_number_index(text)),
        ExpressionKind::Unary {
            operator: UnaryOperator::Negate,
            operand,
        } => sequence_index_literal(operand).map(|integer| integer.and_then(i128::checked_neg)),
        ExpressionKind::Unary {
            operator: UnaryOperator::Positive,
            operand,
        } => sequence_index_literal(operand),
        ExpressionKind::Parenthesized(inner) => sequence_index_literal(inner),
        _ => None,
    }
}

fn literal_number_index(value: &str) -> Option<i128> {
    let normalized = value.replace('_', "");
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = normalized.strip_prefix(prefix) {
            return i128::from_str_radix(digits, radix).ok();
        }
    }
    if let Ok(index) = normalized.parse::<i128>() {
        return Some(index);
    }
    let value = normalized.parse::<f64>().ok()?;
    if !value.is_finite()
        || value.fract() != 0.0
        || value < i128::MIN as f64
        || value > i128::MAX as f64
    {
        return None;
    }
    Some(value as i128)
}

fn direct_identifier(expression: &Expression) -> Option<&Identifier> {
    match &expression.kind {
        ExpressionKind::Identifier(identifier) => Some(identifier),
        ExpressionKind::Parenthesized(inner) => direct_identifier(inner),
        _ => None,
    }
}

fn collect_catch_pattern_type_nodes(pattern: &Pattern, types: &mut Vec<TypeNode>) -> bool {
    match &pattern.kind {
        PatternKind::Binding(_) => true,
        PatternKind::Type { type_node, .. } => {
            types.push(type_node.clone());
            false
        }
        PatternKind::Or(alternatives) => alternatives
            .iter()
            .any(|alternative| collect_catch_pattern_type_nodes(alternative, types)),
        _ => false,
    }
}

fn join_namespace_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}.{name}")
    }
}

fn binding_pattern_identifiers(pattern: &BindingPattern) -> Vec<&Identifier> {
    let mut identifiers = Vec::new();
    match pattern {
        BindingPattern::Identifier(identifier) => identifiers.push(identifier),
        BindingPattern::Array(array) => {
            for element in &array.elements {
                match element {
                    ArrayBindingElement::Binding { pattern, .. } => {
                        identifiers.extend(binding_pattern_identifiers(pattern));
                    }
                    ArrayBindingElement::Hole(_) => {}
                    ArrayBindingElement::Rest(rest) => {
                        identifiers.extend(binding_pattern_identifiers(&rest.pattern));
                    }
                }
            }
        }
    }
    identifiers
}

fn function_signature(parameters: &[Parameter]) -> FunctionSignature {
    FunctionSignature {
        type_parameters: Vec::new(),
        parameters: parameters
            .iter()
            .map(|parameter| ParameterSignature {
                optional: parameter.optional || parameter.default_value.is_some(),
                is_rest: parameter.is_rest,
                type_key: parameter.type_node.as_ref().map(type_key),
                type_kind: parameter
                    .type_node
                    .as_ref()
                    .map(parameter_type_kind)
                    .unwrap_or(ParameterTypeKind::Any),
                type_node: parameter.type_node.clone(),
            })
            .collect(),
    }
}

fn method_signature(
    type_parameters: &[TypeParameter],
    parameters: &[Parameter],
) -> FunctionSignature {
    let type_parameter_names = type_parameters
        .iter()
        .map(|parameter| parameter.name.name.clone())
        .collect::<Vec<_>>();
    FunctionSignature {
        type_parameters: type_parameters
            .iter()
            .map(|parameter| alpha_normalized_type_parameter_key(parameter, &type_parameter_names))
            .collect(),
        parameters: parameters
            .iter()
            .map(|parameter| {
                let normalized_type = parameter
                    .type_node
                    .as_ref()
                    .map(|type_node| alpha_normalized_type_node(type_node, &type_parameter_names));
                ParameterSignature {
                    optional: parameter.optional || parameter.default_value.is_some(),
                    is_rest: parameter.is_rest,
                    type_key: normalized_type.as_ref().map(type_key),
                    type_kind: normalized_type
                        .as_ref()
                        .map(parameter_type_kind)
                        .unwrap_or(ParameterTypeKind::Any),
                    type_node: parameter.type_node.clone(),
                }
            })
            .collect(),
    }
}

#[allow(clippy::too_many_arguments)]
fn callable_contract(
    span: Span,
    access: MemberAccess,
    type_parameters: &[TypeParameter],
    parameters: &[Parameter],
    return_type: Option<&TypeNode>,
    optional: bool,
    is_async: bool,
    is_construct: bool,
) -> CallableContract {
    CallableContract {
        span,
        access,
        type_parameters: type_parameters.to_vec(),
        parameters: parameters
            .iter()
            .map(|parameter| ParameterContract {
                span: parameter.span,
                type_node: parameter.type_node.clone(),
                optional: parameter.optional || parameter.default_value.is_some(),
                is_rest: parameter.is_rest,
            })
            .collect(),
        return_type: return_type.cloned(),
        inferred_return_type: None,
        optional,
        is_async,
        is_construct,
    }
}

fn update_callable_return_type(contracts: &mut [CallableContract], span: Span, inferred: usize) {
    for contract in contracts {
        if contract.span == span {
            contract.inferred_return_type = Some(inferred);
        }
    }
}

fn parameter_type_kind(type_node: &TypeNode) -> ParameterTypeKind {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => match name.name.as_str() {
            "Number" if arguments.is_empty() => ParameterTypeKind::Number,
            "String" if arguments.is_empty() => ParameterTypeKind::String,
            "Boolean" if arguments.is_empty() => ParameterTypeKind::Boolean,
            "BigInt" if arguments.is_empty() => ParameterTypeKind::BigInt,
            "Symbol" if arguments.is_empty() => ParameterTypeKind::Symbol,
            "Array" if arguments.len() == 1 => {
                ParameterTypeKind::Array(Box::new(parameter_type_kind(&arguments[0])))
            }
            "ReadonlyArray" if arguments.len() == 1 => {
                ParameterTypeKind::ReadonlyArray(Box::new(parameter_type_kind(&arguments[0])))
            }
            "Promise" if !arguments.is_empty() => ParameterTypeKind::Promise {
                value: Box::new(parameter_type_kind(&arguments[0])),
                error: arguments
                    .get(1)
                    .map(parameter_type_kind)
                    .map(Box::new)
                    .unwrap_or_else(|| Box::new(ParameterTypeKind::Named("never".to_owned()))),
            },
            "Intersection" if arguments.len() >= 2 => {
                ParameterTypeKind::Intersection(arguments.iter().map(parameter_type_kind).collect())
            }
            "unknown" | "Object" => ParameterTypeKind::Any,
            _ => ParameterTypeKind::Named(name.name.clone()),
        },
        TypeNodeKind::Tuple(elements) => {
            ParameterTypeKind::Tuple(elements.iter().map(parameter_type_kind).collect::<Vec<_>>())
        }
        TypeNodeKind::Array(inner) => {
            ParameterTypeKind::Array(Box::new(parameter_type_kind(inner)))
        }
        TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) => {
            parameter_type_kind(inner)
        }
        _ => ParameterTypeKind::Any,
    }
}

fn required_parameter_count(signature: &FunctionSignature) -> usize {
    signature
        .parameters
        .iter()
        .take_while(|parameter| !parameter.is_rest && !parameter.optional)
        .count()
}

fn maximum_parameter_count(signature: &FunctionSignature) -> Option<usize> {
    signature
        .parameters
        .iter()
        .any(|parameter| parameter.is_rest)
        .then_some(())
        .map_or(Some(signature.parameters.len()), |_| None)
}

fn signature_accepts_argument_count(signature: &FunctionSignature, count: usize) -> bool {
    let minimum = required_parameter_count(signature);
    let maximum = maximum_parameter_count(signature);
    count >= minimum && maximum.is_none_or(|maximum| count <= maximum)
}

fn signature_more_specific(candidate: &FunctionSignature, other: &FunctionSignature) -> bool {
    let candidate_rest = candidate
        .parameters
        .last()
        .is_some_and(|parameter| parameter.is_rest);
    let other_rest = other
        .parameters
        .last()
        .is_some_and(|parameter| parameter.is_rest);
    if candidate_rest && !other_rest {
        return false;
    }
    let mut strictly_more_specific = !candidate_rest && other_rest;
    let candidate_optional = candidate
        .parameters
        .iter()
        .filter(|parameter| parameter.optional)
        .count();
    let other_optional = other
        .parameters
        .iter()
        .filter(|parameter| parameter.optional)
        .count();
    if candidate_optional > other_optional {
        return false;
    }
    strictly_more_specific |= candidate_optional < other_optional;
    for (candidate, other) in candidate.parameters.iter().zip(&other.parameters) {
        let candidate_rank = parameter_type_specificity(&candidate.type_kind);
        let other_rank = parameter_type_specificity(&other.type_kind);
        if candidate_rank < other_rank {
            return false;
        }
        strictly_more_specific |= candidate_rank > other_rank;
    }
    strictly_more_specific
}

fn parameter_type_specificity(kind: &ParameterTypeKind) -> u8 {
    match kind {
        ParameterTypeKind::Any => 0,
        ParameterTypeKind::Named(_) => 1,
        ParameterTypeKind::Array(_)
        | ParameterTypeKind::ReadonlyArray(_)
        | ParameterTypeKind::Promise { .. }
        | ParameterTypeKind::Intersection(_)
        | ParameterTypeKind::Tuple(_)
        | ParameterTypeKind::Number
        | ParameterTypeKind::String
        | ParameterTypeKind::Boolean
        | ParameterTypeKind::BigInt
        | ParameterTypeKind::Symbol => 2,
    }
}

fn member_name_key(name: &MemberName) -> Option<String> {
    match name {
        MemberName::Identifier(identifier) => Some(identifier.name.clone()),
        MemberName::String(string) => Some(string.value.clone()),
        MemberName::Number { text, .. } => Some(text.clone()),
        MemberName::Computed(_) => None,
    }
}

fn parameter_access(parameter: &Parameter) -> MemberAccess {
    if parameter
        .modifiers
        .iter()
        .any(|modifier| matches!(modifier, ParameterModifier::Private))
    {
        MemberAccess::Private
    } else if parameter
        .modifiers
        .iter()
        .any(|modifier| matches!(modifier, ParameterModifier::Protected))
    {
        MemberAccess::Protected
    } else {
        MemberAccess::Public
    }
}

fn display_member_name(class_name: &str, member_name: &str) -> String {
    if class_name.is_empty() {
        member_name.to_owned()
    } else {
        format!("{}.{}", class_name, member_name)
    }
}

fn type_member_name_key(name: &TypeMemberName) -> String {
    match name {
        TypeMemberName::Identifier(identifier) => identifier.name.clone(),
        TypeMemberName::String(string) => string.value.clone(),
        TypeMemberName::Number { text, .. } => text.clone(),
    }
}

fn type_match_arm_key(arm: &TypeMatchArm) -> String {
    format!(
        "{}:{}:{}",
        type_key(&arm.pattern),
        arm.guard.as_ref().map(type_key).unwrap_or_default(),
        match &arm.body {
            TypeMatchArmBody::Type(type_node) => type_key(type_node),
            TypeMatchArmBody::Block(block) => block
                .statements
                .iter()
                .map(|statement| match statement {
                    TypeMatchBlockStatement::Yield { type_node, .. } => {
                        format!("yield({})", type_key(type_node))
                    }
                    TypeMatchBlockStatement::Return { type_node, .. } => {
                        format!("return({})", type_key(type_node))
                    }
                    TypeMatchBlockStatement::Expression {
                        type_node,
                        has_semicolon,
                        ..
                    } => format!("expression({},{has_semicolon})", type_key(type_node)),
                })
                .collect::<Vec<_>>()
                .join(","),
        }
    )
}
