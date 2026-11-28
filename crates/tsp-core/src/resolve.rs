use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use std::collections::{HashMap, HashSet};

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
    ("Function", 0, 0),
    ("Error", 0, 0),
    ("AggregateError", 0, 0),
    ("EvalError", 0, 0),
    ("RangeError", 0, 0),
    ("ReferenceError", 0, 0),
    ("SyntaxError", 0, 0),
    ("TypeError", 0, 0),
    ("URIError", 0, 0),
    ("ModuleLoadError", 0, 0),
    ("RegExp", 0, 0),
    ("Date", 0, 0),
    ("Array", 1, 1),
    ("ReadonlyArray", 1, 1),
    ("Map", 2, 2),
    ("ReadonlyMap", 2, 2),
    ("Set", 1, 1),
    ("ReadonlySet", 1, 1),
    ("WeakMap", 2, 2),
    ("WeakSet", 1, 1),
    ("WeakRef", 1, 1),
    ("Promise", 1, 2),
    ("Awaitable", 1, 2),
    ("Awaited", 1, 1),
    ("AwaitedError", 1, 1),
    ("Iterator", 1, 3),
    ("Iterable", 1, 3),
    ("IteratorResult", 1, 2),
    ("Generator", 1, 3),
    ("Disposable", 0, 1),
    ("SuppressedError", 0, 2),
    ("AbortController", 0, 0),
    ("AbortSignal", 0, 0),
    ("Hashable", 0, 0),
    ("Cloneable", 0, 1),
    ("Equatable", 0, 1),
    ("Comparable", 0, 1),
    ("Addition", 0, 2),
    ("Subtraction", 0, 2),
    ("Multiplication", 0, 2),
    ("Division", 0, 2),
    ("Remainder", 0, 2),
    ("Exponentiation", 0, 2),
    ("BitwiseAnd", 0, 2),
    ("BitwiseOr", 0, 2),
    ("BitwiseXor", 0, 2),
    ("LeftShift", 0, 2),
    ("RightShift", 0, 2),
    ("UnsignedRightShift", 0, 2),
    ("Positive", 0, 1),
    ("Negation", 0, 1),
    ("LogicalNot", 0, 0),
    ("BitwiseNot", 0, 1),
    ("IndexReadable", 2, 2),
    ("IndexWritable", 2, 2),
    ("Union", 2, 2),
    ("Intersection", 2, 2),
    ("Optional", 1, 1),
    ("Nullable", 1, 1),
    ("Nullish", 1, 1),
    ("Constructor", 1, 2),
    ("InstanceType", 1, 1),
    ("ConstructorParameters", 1, 1),
    ("AnnotationTarget", 0, 0),
    ("EvaluationTarget", 0, 0),
    ("PlatformTarget", 0, 0),
    ("ArchitectureTarget", 0, 0),
    ("Ordering", 0, 0),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub diagnostics: Vec<Diagnostic>,
}

pub fn resolve(source_file: &SourceFile) -> Resolution {
    let mut resolver = Resolver::new();
    resolver.resolve_source_file(source_file);
    Resolution {
        diagnostics: resolver.diagnostics,
    }
}

pub fn resolve_source(source: &str) -> Result<SourceFile, Vec<Diagnostic>> {
    let source_file = crate::parse(source)?;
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
    Constructor,
    Enum,
    Interface,
    Namespace,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypeBindingKind {
    Class,
    Interface,
    Enum,
    TypeAlias,
    Namespace,
    Import,
}

#[derive(Debug, Clone, Copy)]
struct TypeBinding {
    span: Span,
    kind: TypeBindingKind,
    arity: Option<TypeArity>,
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

fn type_declarations_merge(existing: TypeBindingKind, incoming: TypeBindingKind) -> bool {
    matches!(
        (existing, incoming),
        (TypeBindingKind::Interface, TypeBindingKind::Interface)
            | (TypeBindingKind::Class, TypeBindingKind::Interface)
            | (TypeBindingKind::Interface, TypeBindingKind::Class)
            | (TypeBindingKind::Namespace, TypeBindingKind::Namespace)
            | (TypeBindingKind::Namespace, TypeBindingKind::Class)
            | (TypeBindingKind::Class, TypeBindingKind::Namespace)
            | (TypeBindingKind::Namespace, TypeBindingKind::Enum)
            | (TypeBindingKind::Enum, TypeBindingKind::Namespace)
    )
}

fn value_declarations_merge(existing: BindingKind, incoming: BindingKind) -> bool {
    matches!(
        (existing, incoming),
        (BindingKind::Function, BindingKind::Function)
            | (
                BindingKind::Interface | BindingKind::Constructor,
                BindingKind::Interface | BindingKind::Constructor
            )
            | (
                BindingKind::Class,
                BindingKind::Interface | BindingKind::Constructor
            )
            | (
                BindingKind::Interface | BindingKind::Constructor,
                BindingKind::Class
            )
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

#[derive(Debug, Clone)]
enum StaticType {
    Tuple(usize),
    Class(String),
    Boolean,
    Number,
    String,
    BigInt,
    Null,
    Undefined,
    Enum(String),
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
    instance_members: HashSet<String>,
    static_members: HashSet<String>,
    instance_access: HashMap<String, MemberAccess>,
    static_access: HashMap<String, MemberAccess>,
    constructor_access: Option<MemberAccess>,
    constructor_signatures: Vec<FunctionSignature>,
    is_abstract: bool,
}

#[derive(Debug, Clone, Default)]
struct EnumInfo {
    members: HashSet<String>,
}

#[derive(Debug, Clone)]
enum MatchDomain {
    Boolean,
    Enum {
        name: String,
        members: HashSet<String>,
    },
}

#[derive(Debug, Clone, Default)]
struct InterfaceContract {
    required_members: HashSet<String>,
    bases: Vec<String>,
    unsupported: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverrideLookup {
    Found,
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
    is_static: bool,
    instance_class: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FunctionSignature {
    parameters: Vec<ParameterSignature>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParameterSignature {
    optional: bool,
    is_rest: bool,
    type_key: Option<String>,
    type_kind: ParameterTypeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParameterTypeKind {
    Any,
    Named(String),
    Number,
    String,
    Boolean,
    BigInt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SignatureCompatibility {
    Accepted,
    Mismatch(usize),
    Unknown,
}

struct Scope {
    id: usize,
    is_function_boundary: bool,
    values: HashMap<String, Binding>,
    types: HashMap<String, TypeBinding>,
    type_parameters: HashSet<String>,
    function_overloads: HashMap<String, Vec<FunctionSignature>>,
}

#[derive(Debug, Clone, Copy)]
struct Context {
    returns_allowed: bool,
    return_value_required: bool,
    await_allowed: bool,
    this_allowed: bool,
    super_allowed: bool,
    break_allowed: bool,
    continue_allowed: bool,
}

struct Resolver {
    diagnostics: Vec<Diagnostic>,
    scopes: Vec<Scope>,
    contexts: Vec<Context>,
    class_contexts: Vec<ClassContext>,
    classes: HashMap<String, ClassInfo>,
    class_definitions: HashSet<String>,
    enums: HashMap<String, EnumInfo>,
    interfaces: HashMap<String, InterfaceContract>,
    types: Vec<StaticType>,
    inferred_types: Vec<HashSet<String>>,
    next_scope_id: usize,
}

impl Resolver {
    fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
            scopes: Vec::new(),
            contexts: vec![Context {
                returns_allowed: false,
                return_value_required: false,
                await_allowed: true,
                this_allowed: false,
                super_allowed: false,
                break_allowed: false,
                continue_allowed: false,
            }],
            class_contexts: Vec::new(),
            classes: HashMap::new(),
            class_definitions: HashSet::new(),
            enums: HashMap::new(),
            interfaces: HashMap::new(),
            types: Vec::new(),
            inferred_types: Vec::new(),
            next_scope_id: 1,
        }
    }

    fn resolve_source_file(&mut self, source_file: &SourceFile) {
        self.push_scope();
        self.install_builtins();
        self.push_scope();

        self.predeclare_scope_bindings(&source_file.statements);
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
            type_parameters: HashSet::new(),
            function_overloads: HashMap::new(),
        });
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn install_builtins(&mut self) {
        for name in [
            "Number",
            "String",
            "Boolean",
            "Error",
            "Promise",
            "Array",
            "Map",
            "Set",
            "Object",
            "Function",
            "AbortController",
            "AbortSignal",
            "NaN",
            "Infinity",
        ] {
            let scope = self.scopes.last_mut().expect("scope exists");
            let scope_id = scope.id;
            scope.values.insert(
                name.to_owned(),
                Binding {
                    kind: BindingKind::Builtin,
                    initialized: true,
                    scope_id,
                    type_id: None,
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
                },
            );
        }
    }

    fn predeclare_scope_bindings(&mut self, statements: &[Statement]) {
        for statement in statements {
            self.predeclare_statement_binding(statement);
        }
    }

    fn predeclare_statement_binding(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Import(import) => self.predeclare_import(import),
            StatementKind::Function(function) => self.declare_function(function),
            StatementKind::Class(class) if !class.name.name.is_empty() => {
                self.register_class(
                    &class.name.name,
                    class.is_abstract,
                    class.extends.as_ref(),
                    &class.members,
                );
                self.declare(&class.name, BindingKind::Class, false);
                self.declare_type_name(
                    &class.name,
                    TypeBindingKind::Class,
                    Some(type_parameter_arity(&class.type_parameters)),
                );
            }
            StatementKind::Interface(interface) => {
                self.register_interface(interface);
                self.declare_type_name(
                    &interface.name,
                    TypeBindingKind::Interface,
                    Some(type_parameter_arity(&interface.type_parameters)),
                );
            }
            StatementKind::Enum(enum_declaration) => {
                self.register_enum(enum_declaration);
                self.declare(&enum_declaration.name, BindingKind::Enum, false);
                self.declare_type_name(
                    &enum_declaration.name,
                    TypeBindingKind::Enum,
                    Some(type_parameter_arity(&enum_declaration.type_parameters)),
                );
            }
            StatementKind::TypeAlias(type_alias) => {
                self.declare_type_name(
                    &type_alias.name,
                    TypeBindingKind::TypeAlias,
                    Some(type_parameter_arity(&type_alias.type_parameters)),
                );
            }
            StatementKind::Namespace(namespace) => {
                if let Some(segment) = namespace.name.segments.last() {
                    self.declare_type_name(segment, TypeBindingKind::Namespace, None);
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
            _ => {}
        }
    }

    fn predeclare_import(&mut self, import: &ImportDeclaration) {
        for local in import_bindings(import) {
            self.declare(local, BindingKind::Import, false);
        }
        for local in import_type_bindings(import) {
            self.declare_type_name(local, TypeBindingKind::Import, None);
        }
    }

    fn initialize_import(&mut self, import: &ImportDeclaration) {
        for local in import_bindings(import) {
            if self.current_scope_contains(&local.name) {
                self.initialize_binding_if_kind(local, BindingKind::Import);
            } else {
                self.declare(local, BindingKind::Import, true);
            }
        }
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
                    (BindingKind::Interface, BindingKind::Constructor) => {
                        binding.kind = BindingKind::Constructor;
                    }
                    (BindingKind::Constructor, BindingKind::Interface) => {}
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
        if let Some(existing) = scope.types.get(&name.name).copied() {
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
            },
        );
        true
    }

    fn register_class(
        &mut self,
        class_name: &str,
        is_abstract: bool,
        extends: Option<&ClassHeritage>,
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
        for member in members {
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    if let Some(name) = member_name_key(&field.name) {
                        let access = MemberAccess::from_modifier(field.modifiers.access);
                        if field.modifiers.is_static {
                            static_members.insert(name.clone());
                            static_access.insert(name.clone(), access);
                        } else {
                            instance_members.insert(name.clone());
                            instance_access.insert(name.clone(), access);
                        }
                        if field.modifiers.is_readonly {
                            if field.modifiers.is_static {
                                static_readonly_fields.insert(name);
                            } else {
                                readonly_fields.insert(name);
                            }
                        }
                    }
                }
                ClassMemberKind::Method(method) => {
                    if let Some(name) = member_name_key(&method.name) {
                        let access = MemberAccess::from_modifier(method.modifiers.access);
                        if method.modifiers.is_static {
                            static_members.insert(name.clone());
                            static_access.insert(name, access);
                        } else {
                            instance_members.insert(name.clone());
                            instance_access.insert(name, access);
                        }
                    }
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    if let Some(name) = member_name_key(&accessor.name) {
                        let access = MemberAccess::from_modifier(accessor.modifiers.access);
                        if accessor.modifiers.is_static {
                            static_members.insert(name.clone());
                            static_access.insert(name, access);
                        } else {
                            instance_members.insert(name.clone());
                            instance_access.insert(name, access);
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
                        }
                    }
                }
                _ => {}
            }
        }
        let bases: Vec<String> = extends
            .and_then(|heritage| match heritage {
                ClassHeritage::Type(type_node) => type_node_class_name(type_node),
                ClassHeritage::Expression(expression) => {
                    direct_identifier(expression).map(|identifier| identifier.name.clone())
                }
            })
            .into_iter()
            .collect();
        self.class_definitions.insert(class_name.to_owned());
        let info = self.classes.entry(class_name.to_owned()).or_default();
        info.readonly_fields.extend(readonly_fields);
        info.static_readonly_fields.extend(static_readonly_fields);
        info.bases.extend(bases);
        info.instance_members.extend(instance_members);
        info.static_members.extend(static_members);
        info.instance_access.extend(instance_access);
        info.static_access.extend(static_access);
        if constructor_access.is_some() {
            info.constructor_access = constructor_access;
        }
        info.constructor_signatures.extend(constructor_signatures);
        info.is_abstract |= is_abstract;
    }

    fn register_enum(&mut self, enum_declaration: &EnumDeclaration) {
        let info = self
            .enums
            .entry(enum_declaration.name.name.clone())
            .or_default();
        info.members.extend(
            enum_declaration
                .members
                .iter()
                .map(|member| member.name.name.clone()),
        );
    }

    fn register_interface(&mut self, interface: &InterfaceDeclaration) {
        let mut readonly_fields = HashSet::new();
        let mut instance_members = HashSet::new();
        let mut instance_access = HashMap::new();
        let mut contract = InterfaceContract::default();
        if interface
            .annotations
            .iter()
            .any(|annotation| annotation_name_ends_with(annotation, "Transparent"))
        {
            contract.unsupported = true;
        }
        for member in &interface.members {
            match &member.kind {
                InterfaceMemberKind::Field(field) => {
                    if let Some(name) = member_name_key(&field.name) {
                        instance_members.insert(name.clone());
                        instance_access.insert(name.clone(), MemberAccess::Public);
                        if field.modifiers.is_readonly {
                            readonly_fields.insert(name.clone());
                        }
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
                            contract.required_members.insert(name);
                        }
                    }
                }
                InterfaceMemberKind::Getter(method) | InterfaceMemberKind::Setter(method) => {
                    if let Some(name) = member_name_key(&method.name) {
                        instance_members.insert(name.clone());
                        instance_access.insert(name.clone(), MemberAccess::Public);
                        if method.body.is_none() && !method.optional {
                            contract.required_members.insert(name);
                        }
                    }
                }
                InterfaceMemberKind::IndexSignature(signature) if signature.readonly => {
                    readonly_fields.insert(format!("[{}]", signature.parameter_name.name));
                    contract.unsupported = true;
                }
                InterfaceMemberKind::IndexSignature(_)
                | InterfaceMemberKind::CallSignature(_)
                | InterfaceMemberKind::ConstructSignature(_)
                | InterfaceMemberKind::Return(_)
                | InterfaceMemberKind::TypeAlias(_) => {
                    contract.unsupported = true;
                }
            }
        }
        contract.bases = interface
            .extends
            .iter()
            .filter_map(type_node_class_name)
            .collect();
        let info = self.classes.entry(interface.name.name.clone()).or_default();
        info.readonly_fields.extend(readonly_fields);
        info.bases.extend(contract.bases.iter().cloned());
        info.instance_members.extend(instance_members);
        info.instance_access.extend(instance_access);

        let merged = self
            .interfaces
            .entry(interface.name.name.clone())
            .or_default();
        merged.required_members.extend(contract.required_members);
        merged.bases.extend(contract.bases);
        merged.unsupported |= contract.unsupported;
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

        for interface_type in implements {
            let Some(interface_name) = type_node_class_name(interface_type) else {
                continue;
            };
            let mut required_members = HashMap::new();
            let mut unsupported = false;
            if !self.collect_interface_requirements(
                &interface_name,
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
        interface_name: &str,
        required_members: &mut HashMap<String, String>,
        unsupported: &mut bool,
        visited: &mut HashSet<String>,
    ) -> bool {
        if !visited.insert(interface_name.to_owned()) {
            return true;
        }
        let Some(contract) = self.interfaces.get(interface_name) else {
            return false;
        };
        for member in &contract.required_members {
            required_members
                .entry(member.clone())
                .or_insert_with(|| interface_name.to_owned());
        }
        *unsupported |= contract.unsupported;
        for base in &contract.bases {
            if !self.collect_interface_requirements(base, required_members, unsupported, visited) {
                return false;
            }
        }
        true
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

    fn known_receiver(&self, expression: &Expression) -> Option<KnownReceiver> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                let binding = self.lookup(&identifier.name)?;
                if binding.kind == BindingKind::Class {
                    Some(KnownReceiver {
                        class_name: identifier.name.clone(),
                        is_static: true,
                        instance_class: None,
                    })
                } else {
                    let StaticType::Class(class_name) = self.binding_static_type(binding)? else {
                        return None;
                    };
                    Some(KnownReceiver {
                        class_name: class_name.clone(),
                        is_static: false,
                        instance_class: Some(class_name),
                    })
                }
            }
            ExpressionKind::This | ExpressionKind::Super => {
                let context = self.class_context()?;
                Some(KnownReceiver {
                    class_name: context.name.clone(),
                    is_static: context.is_static,
                    instance_class: (!context.is_static).then(|| context.name.clone()),
                })
            }
            ExpressionKind::New { callee, .. } | ExpressionKind::Call { callee, .. } => {
                let identifier = direct_identifier(callee)?;
                if !self.classes.contains_key(&identifier.name) {
                    return None;
                }
                Some(KnownReceiver {
                    class_name: identifier.name.clone(),
                    is_static: false,
                    instance_class: Some(identifier.name.clone()),
                })
            }
            ExpressionKind::Parenthesized(inner) => self.known_receiver(inner),
            ExpressionKind::As { expression, .. } => self.known_receiver(expression),
            _ => None,
        }
    }

    fn check_member_access(&mut self, object: &Expression, member: &str, span: Span) {
        let Some(receiver) = self.known_receiver(object) else {
            return;
        };
        let Some((owner, member_is_static, access)) =
            self.find_member(&receiver.class_name, member, receiver.is_static)
        else {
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

    fn match_domain(&self, subject: &Expression) -> Option<MatchDomain> {
        let binding = match &subject.kind {
            ExpressionKind::Identifier(identifier) => self.lookup(&identifier.name)?,
            ExpressionKind::Parenthesized(inner) => return self.match_domain(inner),
            _ => return None,
        };
        match self.binding_static_type(binding)? {
            StaticType::Boolean => Some(MatchDomain::Boolean),
            StaticType::Enum(name) => {
                let members = self.enums.get(&name)?.members.clone();
                Some(MatchDomain::Enum { name, members })
            }
            _ => None,
        }
    }

    fn check_match_exhaustiveness(&mut self, match_expression: &MatchExpression) {
        let Some(domain) = self.match_domain(&match_expression.subject) else {
            return;
        };
        let mut covered = HashSet::new();
        let mut catch_all = false;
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
        self.report_missing_match_members(
            &domain,
            &covered,
            catch_all,
            uncertain,
            match_expression.span,
        );
    }

    fn check_type_match_exhaustiveness(&mut self, match_expression: &TypeMatchExpression) {
        let Some(domain) = self.type_match_domain(&match_expression.subject) else {
            return;
        };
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
            catch_all,
            uncertain,
            match_expression.span,
        );
    }

    fn type_match_domain(&self, subject: &TypeNode) -> Option<MatchDomain> {
        match &subject.kind {
            TypeNodeKind::Named { name, .. } if name.name == "Boolean" => {
                Some(MatchDomain::Boolean)
            }
            TypeNodeKind::Named { name, .. } => {
                let members = self.enums.get(&name.name)?.members.clone();
                Some(MatchDomain::Enum {
                    name: name.name.clone(),
                    members,
                })
            }
            TypeNodeKind::Parenthesized(inner) => self.type_match_domain(inner),
            _ => None,
        }
    }

    fn report_missing_match_members(
        &mut self,
        domain: &MatchDomain,
        covered: &HashSet<String>,
        catch_all: bool,
        uncertain: bool,
        span: Span,
    ) {
        if catch_all || uncertain {
            return;
        }
        let (prefix, missing) = match domain {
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
            MatchDomain::Enum { name, members } => (
                name.as_str(),
                members
                    .iter()
                    .filter(|member| !covered.contains(member.as_str()))
                    .cloned()
                    .collect::<Vec<_>>(),
            ),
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
                return OverrideLookup::Found;
            }
            if opposite.contains(member) {
                wrong_static = true;
            }
            pending.extend(base_info.bases.iter().cloned());
        }

        if wrong_static {
            OverrideLookup::StaticMismatch
        } else if saw_known_base {
            OverrideLookup::NotFound
        } else {
            OverrideLookup::Unknown
        }
    }

    fn check_member_overrides(&mut self, class_name: &str, members: &[ClassMember]) {
        for member in members {
            let (name, is_static) = match &member.kind {
                ClassMemberKind::Field(field) if field.modifiers.is_override => {
                    (member_name_key(&field.name), field.modifiers.is_static)
                }
                ClassMemberKind::Method(method) if method.modifiers.is_override => {
                    (member_name_key(&method.name), method.modifiers.is_static)
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor)
                    if accessor.modifiers.is_override =>
                {
                    (
                        member_name_key(&accessor.name),
                        accessor.modifiers.is_static,
                    )
                }
                _ => continue,
            };
            let Some(name) = name else {
                continue;
            };
            match self.override_target(class_name, &name, is_static) {
                OverrideLookup::Found | OverrideLookup::Unknown => {}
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

    fn intern_type(&mut self, static_type: StaticType) -> usize {
        if let Some(index) = self
            .types
            .iter()
            .position(|candidate| static_type_key(candidate) == static_type_key(&static_type))
        {
            return index;
        }
        let index = self.types.len();
        self.types.push(static_type);
        index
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

    fn binding_static_type(&self, binding: Binding) -> Option<StaticType> {
        binding
            .type_id
            .and_then(|index| self.types.get(index))
            .cloned()
    }

    fn static_type_for_annotation(&mut self, type_node: &TypeNode) -> Option<usize> {
        let static_type = match &type_node.kind {
            TypeNodeKind::Named { name, .. } => match name.name.as_str() {
                "Number" => StaticType::Number,
                "String" => StaticType::String,
                "Boolean" => StaticType::Boolean,
                "BigInt" => StaticType::BigInt,
                "null" => StaticType::Null,
                "undefined" => StaticType::Undefined,
                name if self.enums.contains_key(name) => StaticType::Enum(name.to_owned()),
                name if self.classes.contains_key(name) => StaticType::Class(name.to_owned()),
                _ => return None,
            },
            TypeNodeKind::Parenthesized(inner) => {
                return self.static_type_for_annotation(inner);
            }
            TypeNodeKind::Readonly(inner) => {
                return self.static_type_for_annotation(inner);
            }
            TypeNodeKind::Tuple(elements) if tuple_has_static_length(elements) => {
                StaticType::Tuple(elements.len())
            }
            _ => return None,
        };
        Some(self.intern_type(static_type))
    }

    fn static_type_for_expression(&mut self, expression: &Expression) -> Option<usize> {
        match &expression.kind {
            ExpressionKind::Parenthesized(inner) => return self.static_type_for_expression(inner),
            ExpressionKind::Identifier(identifier) => {
                let binding = self.lookup(&identifier.name)?;
                return binding
                    .type_id
                    .filter(|_| self.binding_static_type(binding).is_some());
            }
            ExpressionKind::NumberLiteral(_) => {
                return Some(self.intern_type(StaticType::Number));
            }
            ExpressionKind::StringLiteral(_) | ExpressionKind::Template(_) => {
                return Some(self.intern_type(StaticType::String));
            }
            ExpressionKind::BigIntLiteral(_) => {
                return Some(self.intern_type(StaticType::BigInt));
            }
            ExpressionKind::BooleanLiteral(_) => {
                return Some(self.intern_type(StaticType::Boolean));
            }
            ExpressionKind::NullLiteral => return Some(self.intern_type(StaticType::Null)),
            ExpressionKind::UndefinedLiteral => {
                return Some(self.intern_type(StaticType::Undefined));
            }
            ExpressionKind::Call { callee, .. } | ExpressionKind::New { callee, .. } => {
                let identifier = direct_identifier(callee)?;
                if self.classes.contains_key(&identifier.name) {
                    return Some(self.intern_type(StaticType::Class(identifier.name.clone())));
                }
            }
            ExpressionKind::Member { object, .. } => {
                let identifier = direct_identifier(object)?;
                let binding = self.lookup(&identifier.name)?;
                if binding.kind == BindingKind::Enum {
                    return Some(self.intern_type(StaticType::Enum(identifier.name.clone())));
                }
            }
            ExpressionKind::As { type_node, .. } => {
                return self.static_type_for_annotation(type_node);
            }
            _ => {}
        }
        None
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
            .find_map(|scope| scope.types.get(name).copied())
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
                self.check_type_reference(name, arguments.len());
            }
            TypeNodeKind::Qualified { name, arguments } => {
                for argument in arguments {
                    self.resolve_type_node(argument);
                }
                let Some(first) = name.segments.first() else {
                    return;
                };
                let known = self.is_type_parameter(&first.name)
                    || self.lookup_type_name(&first.name)
                    || self.lookup(&first.name).is_some_and(|binding| {
                        matches!(
                            binding.kind,
                            BindingKind::Namespace
                                | BindingKind::Import
                                | BindingKind::Class
                                | BindingKind::Enum
                                | BindingKind::Builtin
                        )
                    });
                if !known {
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

    fn check_type_reference(&mut self, name: &Identifier, argument_count: usize) {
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
    }

    fn unknown_type(&mut self, name: &str, span: Span) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "unknown-type",
            format!("cannot find type name `{name}`"),
        ));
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
        } else if self.is_type_parameter(&identifier.name) {
            self.diagnostics.push(Diagnostic::error(
                identifier.span,
                format!(
                    "type parameter `{}` cannot be used as a value",
                    identifier.name
                ),
            ));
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
            if is_new && binding.kind == BindingKind::Function {
                self.diagnostics.push(Diagnostic::error(
                    identifier.span,
                    format!(
                        "cannot construct ordinary function `{}`; ordinary functions are not constructors",
                        identifier.name
                    ),
                ));
            }
            if binding.kind == BindingKind::Class {
                self.check_constructor_access(&identifier.name, false, identifier.span);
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

        false
    }

    fn lookup_function_signatures(&self, name: &str) -> Option<Vec<FunctionSignature>> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.function_overloads.get(name).cloned())
    }

    fn check_call_argument_count(
        &mut self,
        callee: &Expression,
        arguments: &[CallArgument],
        trailing_closure: bool,
        is_new: bool,
    ) {
        if arguments
            .iter()
            .any(|argument| matches!(argument, CallArgument::Spread(_)))
        {
            return;
        }
        let Some(identifier) = direct_identifier(callee) else {
            return;
        };
        let Some(binding) = self.lookup(&identifier.name) else {
            return;
        };
        if is_new && binding.kind == BindingKind::Function {
            return;
        }
        let signatures = match binding.kind {
            BindingKind::Function => self.lookup_function_signatures(&identifier.name),
            BindingKind::Class => self
                .classes
                .get(&identifier.name)
                .map(|info| info.constructor_signatures.clone())
                .filter(|signatures| !signatures.is_empty()),
            _ => None,
        };
        let Some(signatures) = signatures else {
            return;
        };
        let argument_count = arguments.len() + usize::from(trailing_closure);
        let mut count_matched = false;
        let mut unknown = false;
        let mut mismatch = None;
        for signature in &signatures {
            if !signature_accepts_argument_count(signature, argument_count) {
                continue;
            }
            count_matched = true;
            match self.signature_compatibility(signature, arguments, trailing_closure) {
                SignatureCompatibility::Accepted => return,
                SignatureCompatibility::Unknown => unknown = true,
                SignatureCompatibility::Mismatch(index) => mismatch = Some(index),
            }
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

    fn signature_compatibility(
        &mut self,
        signature: &FunctionSignature,
        arguments: &[CallArgument],
        trailing_closure: bool,
    ) -> SignatureCompatibility {
        let mut unknown = trailing_closure;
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
            let Some(static_type) = self.static_type_for_expression(expression) else {
                unknown = true;
                continue;
            };
            match self.parameter_accepts_static_type(
                &parameter.type_kind,
                self.types
                    .get(static_type)
                    .expect("interned static type must exist"),
            ) {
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

    fn parameter_accepts_static_type(
        &self,
        parameter: &ParameterTypeKind,
        argument: &StaticType,
    ) -> Option<bool> {
        match parameter {
            ParameterTypeKind::Any => None,
            ParameterTypeKind::Number => Some(matches!(argument, StaticType::Number)),
            ParameterTypeKind::String => Some(matches!(argument, StaticType::String)),
            ParameterTypeKind::Boolean => Some(matches!(argument, StaticType::Boolean)),
            ParameterTypeKind::BigInt => Some(matches!(argument, StaticType::BigInt)),
            ParameterTypeKind::Named(name) if name == "null" => {
                Some(matches!(argument, StaticType::Null))
            }
            ParameterTypeKind::Named(name) if name == "undefined" => {
                Some(matches!(argument, StaticType::Undefined))
            }
            ParameterTypeKind::Named(name) if self.enums.contains_key(name) => Some(matches!(
                argument,
                StaticType::Enum(actual) if actual == name
            )),
            ParameterTypeKind::Named(name) if self.classes.contains_key(name) => {
                Some(match argument {
                    StaticType::Class(actual) => self.class_derives_from(actual, name),
                    StaticType::Null | StaticType::Undefined => false,
                    _ => false,
                })
            }
            ParameterTypeKind::Named(_) => None,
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
                let kind = if interface_has_construct_signature(interface) {
                    BindingKind::Constructor
                } else {
                    BindingKind::Interface
                };
                self.declare(&interface.name, kind, true);
                self.push_scope();
                self.resolve_type_parameters(&interface.type_parameters);
                for parent in &interface.extends {
                    self.resolve_type_node(parent);
                }
                for member in &interface.members {
                    if let InterfaceMemberKind::TypeAlias(type_alias) = &member.kind {
                        self.declare_type_name(
                            &type_alias.name,
                            TypeBindingKind::TypeAlias,
                            Some(type_parameter_arity(&type_alias.type_parameters)),
                        );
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
                            self.resolve_callable(
                                &method.type_parameters,
                                &method.parameters,
                                method.return_type.as_ref(),
                                &body.statements,
                                true,
                                method.is_async,
                                method.is_generator,
                            );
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
                if let Some(segment) = namespace.name.segments.last() {
                    self.declare(segment, BindingKind::Namespace, true);
                }
                self.push_scope();
                self.predeclare_scope_bindings(&namespace.body);
                for statement in &namespace.body {
                    self.resolve_statement(statement, true);
                }
                self.resolve_export_lists(&namespace.body);
                self.pop_scope();
            }
            StatementKind::Annotation(annotation) => {
                self.declare(&annotation.name, BindingKind::Const, true);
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
                self.predeclare_scope_bindings(&declare_global.body);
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
                self.resolve_for_each_binding(&for_in_statement.binding);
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
                self.push_scope();
                self.resolve_for_each_binding(&for_of_statement.binding);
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
                    self.initialize_binding_if_kind(&declaration.name, BindingKind::Const);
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
                self.resolve_expression(initializer);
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
                    declaration
                        .initializer
                        .as_ref()
                        .and_then(|initializer| self.static_type_for_expression(initializer))
                } else {
                    None
                };
                self.set_binding_type(&identifier.name, declared_type.or(inferred_type));
            }
            self.resolve_binding_pattern_defaults(&declaration.pattern);
        }
    }

    fn resolve_for_each_binding(&mut self, binding: &ForEachBinding) {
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
                        if let Some(identifier) = declaration.pattern.as_identifier() {
                            self.set_binding_type(&identifier.name, type_id);
                        }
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
        self.resolve_block(&try_statement.body);

        for (index, catch_clause) in try_statement.catch_clauses.iter().enumerate() {
            if catch_clause.parameter.is_none() && index + 1 != try_statement.catch_clauses.len() {
                self.diagnostics.push(Diagnostic::error(
                    catch_clause.span,
                    "a catch-all clause must be the last catch clause",
                ));
            }

            self.push_scope();
            if let Some(parameter) = &catch_clause.parameter {
                if let Some(pattern) = &parameter.pattern {
                    self.resolve_pattern_types(pattern);
                    self.declare_catch_pattern(pattern);
                } else if !parameter.name.name.is_empty() {
                    self.declare(&parameter.name, BindingKind::Const, true);
                }
                if let Some(type_node) = &parameter.type_node {
                    self.resolve_type_node(type_node);
                    let type_id = self.static_type_for_annotation(type_node);
                    self.set_binding_type(&parameter.name.name, type_id);
                }
                if let Some(guard) = &parameter.guard {
                    self.resolve_expression(guard);
                }
            }
            self.resolve_block(&catch_clause.body);
            self.pop_scope();
        }

        if let Some(finally_body) = &try_statement.finally_body {
            self.resolve_block(finally_body);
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

    fn resolve_block(&mut self, block: &BlockStatement) {
        self.push_scope();
        self.predeclare_scope_bindings(&block.statements);
        for statement in &block.statements {
            self.resolve_statement(statement, false);
        }
        self.pop_scope();
    }

    fn resolve_function(&mut self, function: &FunctionDeclaration) {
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
    ) {
        let return_value_required =
            !is_generator && return_type_requires_value(return_type, await_allowed);
        self.push_context(Context {
            returns_allowed: true,
            return_value_required,
            await_allowed,
            this_allowed,
            super_allowed: this_allowed,
            break_allowed: false,
            continue_allowed: false,
        });
        self.push_function_scope();
        self.resolve_type_parameters(type_parameters);
        self.resolve_parameters(parameters);
        if let Some(return_type) = return_type {
            self.resolve_type_node(return_type);
        }
        self.predeclare_scope_bindings(body);
        for statement in body {
            self.resolve_statement(statement, false);
        }
        self.pop_scope();
        self.pop_context();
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

    fn resolve_parameters(&mut self, parameters: &[Parameter]) {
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
                let type_id = self.static_type_for_annotation(type_node);
                if let Some(identifier) = parameter.pattern.as_identifier() {
                    self.set_binding_type(&identifier.name, type_id);
                }
            }
            if let Some(default_value) = &parameter.default_value {
                self.resolve_expression(default_value);
            }
            self.resolve_binding_pattern_defaults(&parameter.pattern);
        }
    }

    fn resolve_class(&mut self, class: &ClassDeclaration) {
        self.register_class(
            &class.name.name,
            class.is_abstract,
            class.extends.as_ref(),
            &class.members,
        );
        self.check_member_overrides(&class.name.name, &class.members);
        self.push_scope();
        self.resolve_type_parameters(&class.type_parameters);
        self.resolve_class_heritage(class.extends.as_ref(), &class.implements);
        self.resolve_class_members(&class.name.name, &class.members);
        self.check_implements_contracts(&class.name.name, &class.implements);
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
            self.register_class(
                &name.name,
                class.is_abstract,
                class.extends.as_ref(),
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
                        await_allowed: false,
                        this_allowed: true,
                        super_allowed: true,
                        break_allowed: false,
                        continue_allowed: false,
                    });
                    self.resolve_expression(initializer);
                    self.pop_context();
                    self.pop_class_context();
                }
                ClassMemberKind::Method(method) => {
                    if let Some(name) = member_name_key(&method.name) {
                        let key = (name.clone(), method.modifiers.is_static);
                        let signature = function_signature(&method.parameters);
                        let signatures = method_signatures.entry(key).or_default();
                        if signatures.contains(&signature) {
                            self.diagnostics.push(Diagnostic::error(
                                method.name.span(),
                                format!(
                                    "duplicate function overload `{}` with the same parameter signature",
                                    display_member_name(class_name, &name)
                                ),
                            ));
                        } else {
                            signatures.push(signature);
                        }
                    }
                    self.push_class_context(class_name, false, method.modifiers.is_static, false);
                    self.resolve_callable(
                        &method.type_parameters,
                        &method.parameters,
                        method.return_type.as_ref(),
                        &method.body.statements,
                        true,
                        method.is_async,
                        method.is_generator,
                    );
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
                        await_allowed: false,
                        this_allowed: true,
                        super_allowed: true,
                        break_allowed: false,
                        continue_allowed: false,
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

    fn resolve_arrow(&mut self, arrow: &ArrowFunctionExpression) {
        let this_allowed = self.context().this_allowed;
        self.push_context(Context {
            returns_allowed: true,
            return_value_required: return_type_requires_value(
                arrow.return_type.as_ref(),
                arrow.is_async,
            ),
            await_allowed: arrow.is_async,
            this_allowed,
            super_allowed: self.context().super_allowed,
            break_allowed: false,
            continue_allowed: false,
        });
        self.push_function_scope();
        self.resolve_type_parameters(&arrow.type_parameters);
        self.resolve_parameters(&arrow.parameters);
        if let Some(return_type) = &arrow.return_type {
            self.resolve_type_node(return_type);
        }

        match &arrow.body {
            ArrowFunctionBody::Block(block) => {
                self.predeclare_scope_bindings(&block.statements);
                for statement in &block.statements {
                    self.resolve_statement(statement, false);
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
            }
        }

        self.pop_scope();
        self.pop_context();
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
            } => self.check_readonly_member_assignment(object, property),
            ExpressionKind::Index { object, index, .. } => {
                if let ExpressionKind::StringLiteral(property) = &index.kind {
                    self.check_readonly_member_assignment_by_name(
                        object,
                        &property.value,
                        index.span,
                    );
                }
            }
            ExpressionKind::Parenthesized(inner) => self.check_assignment_target(inner),
            _ => {}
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

    fn check_static_tuple_index(&mut self, object: &Expression, index: &Expression) {
        let ExpressionKind::Identifier(identifier) = &object.kind else {
            return;
        };
        let Some(binding) = self.lookup(&identifier.name) else {
            return;
        };
        let Some(StaticType::Tuple(length)) = self.binding_static_type(binding) else {
            return;
        };
        let Some(index_value) = static_tuple_index(index) else {
            return;
        };
        if index_value < 0 || index_value as usize >= length {
            self.diagnostics.push(Diagnostic::error_with_code(
                index.span,
                "tuple-index-out-of-bounds",
                format!(
                    "tuple index {index_value} is out of bounds; `{}` has {length} element(s)",
                    identifier.name
                ),
            ));
        }
    }

    fn resolve_expression(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => self.resolve_identifier(identifier),
            ExpressionKind::Member {
                object,
                property,
                optional: _,
            } => {
                self.resolve_expression(object);
                self.check_member_access(object, &property.name, property.span);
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
                self.check_static_tuple_index(object, index);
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
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                optional: _,
            } => {
                if matches!(&callee.kind, ExpressionKind::Super) {
                    self.check_super_constructor_access(callee.span);
                }
                if !self.resolve_direct_callee(callee, false) {
                    self.resolve_expression(callee);
                }
                for type_argument in type_arguments {
                    self.resolve_type_node(type_argument);
                }
                for argument in arguments {
                    self.resolve_call_argument(argument);
                }
                if let Some(closure) = trailing_closure {
                    self.resolve_arrow(closure);
                }
                self.check_call_argument_count(
                    callee,
                    arguments,
                    trailing_closure.is_some(),
                    false,
                );
            }
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            self.resolve_expression(expression);
                        }
                        ArrayElement::Spread(spread) => {
                            self.resolve_expression(&spread.argument);
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => self.resolve_expression(inner),
            ExpressionKind::Unary { operand, .. } => self.resolve_expression(operand),
            ExpressionKind::Update { operand, .. } => {
                self.check_assignment_target(operand);
                self.resolve_expression(operand);
            }
            ExpressionKind::Binary { left, right, .. } => {
                self.resolve_expression(left);
                self.resolve_expression(right);
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                self.resolve_expression(value);
                self.resolve_type_node(type_node);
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
                operator: _,
                value,
            } => {
                self.check_assignment_target(target);
                self.resolve_expression(target);
                self.resolve_expression(value);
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
                for type_argument in type_arguments {
                    self.resolve_type_node(type_argument);
                }
                for argument in arguments {
                    self.resolve_call_argument(argument);
                }
                if let Some(closure) = trailing_closure {
                    self.resolve_arrow(closure);
                }
                self.check_call_argument_count(callee, arguments, trailing_closure.is_some(), true);
            }
            ExpressionKind::Await(inner) => {
                if !self.context().await_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        expression.span,
                        "`await` is only allowed at module top level or inside an async function",
                    ));
                }
                self.resolve_expression(inner);
            }
            ExpressionKind::Arrow(arrow) => self.resolve_arrow(arrow),
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.resolve_expression(argument);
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
            }
            ExpressionKind::Match(match_expression) => {
                self.resolve_expression(&match_expression.subject);
                for arm in &match_expression.arms {
                    self.push_scope();
                    self.resolve_pattern_types(&arm.pattern);
                    self.declare_match_pattern_bindings(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.resolve_expression(guard);
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => {
                            self.resolve_expression(expression);
                        }
                        MatchArmBody::Block(block) => self.resolve_block(block),
                    }
                    self.pop_scope();
                }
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

    fn resolve_call_argument(&mut self, argument: &CallArgument) {
        match argument {
            CallArgument::Expression(expression) => self.resolve_expression(expression),
            CallArgument::Spread(spread) => self.resolve_expression(&spread.argument),
        }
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
            PatternKind::Enum { payload, .. } => {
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
            let ExportKind::Named {
                is_type_only: export_is_type_only,
                specifiers,
                source,
            } = &export.kind
            else {
                continue;
            };
            if source.is_some() {
                continue;
            }

            for specifier in specifiers {
                let Some(local) = specifier.local.as_identifier() else {
                    continue;
                };
                let is_type_only = *export_is_type_only || specifier.is_type_only;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockFlow {
    Returns,
    FallsThrough,
    Unknown,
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
            } else if matches!(
                expression_statement.expression.kind,
                ExpressionKind::Match(_)
            ) {
                BlockFlow::Unknown
            } else {
                BlockFlow::FallsThrough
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

fn static_type_key(static_type: &StaticType) -> String {
    match static_type {
        StaticType::Tuple(length) => format!("tuple:{length}"),
        StaticType::Class(name) => format!("class:{name}"),
        StaticType::Boolean => "boolean".to_owned(),
        StaticType::Number => "number".to_owned(),
        StaticType::String => "string".to_owned(),
        StaticType::BigInt => "bigint".to_owned(),
        StaticType::Null => "null".to_owned(),
        StaticType::Undefined => "undefined".to_owned(),
        StaticType::Enum(name) => format!("enum:{name}"),
    }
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
            payload: _,
        } => {
            let owner = name.segments.last().map(|segment| segment.name.as_str());
            match domain {
                MatchDomain::Enum {
                    name: expected,
                    members,
                } if owner == Some(expected.as_str()) && members.contains(&member.name) => {
                    covered.insert(member.name.clone());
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
        | PatternKind::Array(_)
        | PatternKind::Hole
        | PatternKind::Rest(_) => *uncertain = true,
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
        TypeNodeKind::Wildcard | TypeNodeKind::Infer { .. } => *catch_all = true,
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

fn type_node_class_name(type_node: &TypeNode) -> Option<String> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.clone()),
        TypeNodeKind::Parenthesized(inner) => type_node_class_name(inner),
        _ => None,
    }
}

fn static_tuple_index(expression: &Expression) -> Option<i128> {
    match &expression.kind {
        ExpressionKind::NumberLiteral(text) => {
            let normalized = text.replace('_', "");
            if normalized.contains(['.', 'e', 'E']) {
                return None;
            }
            normalized.parse().ok()
        }
        ExpressionKind::Unary {
            operator: UnaryOperator::Negate,
            operand,
        } => static_tuple_index(operand).map(|index| -index),
        ExpressionKind::Unary {
            operator: UnaryOperator::Positive,
            operand,
        } => static_tuple_index(operand),
        ExpressionKind::Parenthesized(inner) => static_tuple_index(inner),
        _ => None,
    }
}

fn interface_has_construct_signature(interface: &InterfaceDeclaration) -> bool {
    interface
        .members
        .iter()
        .any(|member| matches!(member.kind, InterfaceMemberKind::ConstructSignature(_)))
}

fn direct_identifier(expression: &Expression) -> Option<&Identifier> {
    match &expression.kind {
        ExpressionKind::Identifier(identifier) => Some(identifier),
        ExpressionKind::Parenthesized(inner) => direct_identifier(inner),
        _ => None,
    }
}

fn function_signature(parameters: &[Parameter]) -> FunctionSignature {
    FunctionSignature {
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
            })
            .collect(),
    }
}

fn parameter_type_kind(type_node: &TypeNode) -> ParameterTypeKind {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } if arguments.is_empty() => match name.name.as_str()
        {
            "Number" => ParameterTypeKind::Number,
            "String" => ParameterTypeKind::String,
            "Boolean" => ParameterTypeKind::Boolean,
            "BigInt" => ParameterTypeKind::BigInt,
            "unknown" | "Object" => ParameterTypeKind::Any,
            _ => ParameterTypeKind::Named(name.name.clone()),
        },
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

fn annotation_name_ends_with(annotation: &Annotation, name: &str) -> bool {
    annotation
        .name
        .segments
        .last()
        .is_some_and(|segment| segment.name == name)
}

fn display_member_name(class_name: &str, member_name: &str) -> String {
    if class_name.is_empty() {
        member_name.to_owned()
    } else {
        format!("{}.{}", class_name, member_name)
    }
}

pub(crate) fn type_key(type_node: &TypeNode) -> String {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => {
            format!("named({};{})", name.name, type_arguments_key(arguments))
        }
        TypeNodeKind::Qualified { name, arguments } => format!(
            "qualified({};{})",
            entity_name_key(name),
            type_arguments_key(arguments)
        ),
        TypeNodeKind::Infer { name, .. } => format!("infer({})", name.name),
        TypeNodeKind::Wildcard => "wildcard".to_owned(),
        TypeNodeKind::Literal(literal) => format!("literal({})", type_literal_key(literal)),
        TypeNodeKind::TypeQuery(query) => match &query.operand {
            TypeQueryOperand::EntityName(name) => {
                format!("typeof({})", entity_name_key(name))
            }
            TypeQueryOperand::Import(source) => {
                format!("import_typeof({:?})", source.value)
            }
        },
        TypeNodeKind::Array(inner) => format!("array({})", type_key(inner)),
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => format!(
            "indexed_access({};{})",
            type_key(object_type),
            type_key(index_type)
        ),
        TypeNodeKind::Readonly(inner) => format!("readonly({})", type_key(inner)),
        TypeNodeKind::Tuple(elements) => format!("tuple({})", type_list_key(elements)),
        TypeNodeKind::Optional(inner) => format!("optional({})", type_key(inner)),
        TypeNodeKind::Rest(inner) => format!("rest({})", type_key(inner)),
        TypeNodeKind::NamedTupleElement {
            name,
            optional,
            type_node,
        } => format!(
            "named_tuple({};{};{})",
            name.name,
            optional,
            type_key(type_node)
        ),
        TypeNodeKind::Parenthesized(inner) => type_key(inner),
        TypeNodeKind::Function(function) => type_function_key(function),
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => format!(
            "conditional({};{};{};{})",
            type_key(check_type),
            type_key(extends_type),
            type_key(true_type),
            type_key(false_type)
        ),
        TypeNodeKind::Comparison {
            left,
            operator,
            right,
        } => format!(
            "comparison({};{:?};{})",
            type_key(left),
            operator,
            type_key(right)
        ),
        TypeNodeKind::Object(object) => format!("object({})", type_object_key(object)),
        TypeNodeKind::Mapped(mapped) => format!(
            "mapped({};{};{};{};{:?};{:?})",
            mapped.type_parameter.name,
            type_key(&mapped.constraint),
            mapped
                .name_type
                .as_ref()
                .map(|name_type| type_key(name_type))
                .unwrap_or_default(),
            type_key(&mapped.value_type),
            mapped.optional,
            mapped.readonly
        ),
        TypeNodeKind::TemplateLiteral(template) => format!(
            "template({};{})",
            template
                .quasis
                .iter()
                .map(|quasi| format!("{:?}", quasi.raw))
                .collect::<Vec<_>>()
                .join(","),
            type_list_key(&template.types)
        ),
        TypeNodeKind::Match(match_expression) => format!(
            "match({};{})",
            type_key(&match_expression.subject),
            match_expression
                .arms
                .iter()
                .map(type_match_arm_key)
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

fn type_arguments_key(arguments: &[TypeNode]) -> String {
    type_list_key(arguments)
}

fn type_list_key(types: &[TypeNode]) -> String {
    types.iter().map(type_key).collect::<Vec<_>>().join(",")
}

fn entity_name_key(name: &EntityName) -> String {
    name.segments
        .iter()
        .map(|segment| segment.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

fn type_literal_key(literal: &TypeLiteral) -> String {
    match literal {
        TypeLiteral::String(value) => format!("string({:?})", value.value),
        TypeLiteral::Number(value) => format!("number({})", value),
        TypeLiteral::BigInt(value) => format!("bigint({})", value),
        TypeLiteral::Boolean(value) => format!("boolean({})", value),
        TypeLiteral::Null => "null".to_owned(),
        TypeLiteral::Undefined => "undefined".to_owned(),
    }
}

fn type_parameter_key(parameter: &TypeParameter) -> String {
    format!(
        "{}:{}:{}",
        parameter.name.name,
        parameter
            .constraint
            .as_ref()
            .map(type_key)
            .unwrap_or_default(),
        parameter.default.as_ref().map(type_key).unwrap_or_default()
    )
}

fn type_function_key(function: &TypeFunction) -> String {
    format!(
        "function({};{};{};{};{})",
        function.is_construct,
        function
            .type_parameters
            .iter()
            .map(type_parameter_key)
            .collect::<Vec<_>>()
            .join(","),
        function
            .parameters
            .iter()
            .map(|parameter| format!(
                "{}:{}:{}",
                parameter.optional,
                parameter.is_rest,
                type_key(&parameter.type_node)
            ))
            .collect::<Vec<_>>()
            .join(","),
        type_key(&function.type_node),
        function.parameters.len()
    )
}

fn type_object_key(object: &TypeObject) -> String {
    object
        .members
        .iter()
        .map(|member| match &member.kind {
            TypeMemberKind::Property(property) => format!(
                "property({};{};{};{})",
                property.readonly,
                type_member_name_key(&property.name),
                property.optional,
                type_key(&property.type_node)
            ),
            TypeMemberKind::Method(method) => format!(
                "method({};{};{};{};{})",
                type_member_name_key(&method.name),
                method.optional,
                method
                    .type_parameters
                    .iter()
                    .map(type_parameter_key)
                    .collect::<Vec<_>>()
                    .join(","),
                method
                    .parameters
                    .iter()
                    .map(|parameter| format!(
                        "{}:{}:{}",
                        parameter.optional,
                        parameter.is_rest,
                        type_key(&parameter.type_node)
                    ))
                    .collect::<Vec<_>>()
                    .join(","),
                method
                    .return_type
                    .as_ref()
                    .map(type_key)
                    .unwrap_or_default()
            ),
            TypeMemberKind::Getter(method) => format!(
                "getter({};{})",
                type_member_name_key(&method.name),
                method
                    .return_type
                    .as_ref()
                    .map(type_key)
                    .unwrap_or_default()
            ),
            TypeMemberKind::Setter(method) => format!(
                "setter({};{})",
                type_member_name_key(&method.name),
                method
                    .return_type
                    .as_ref()
                    .map(type_key)
                    .unwrap_or_default()
            ),
            TypeMemberKind::CallSignature(function) => {
                format!("call({})", type_function_key(function))
            }
            TypeMemberKind::ConstructSignature(function) => {
                format!("construct({})", type_function_key(function))
            }
            TypeMemberKind::IndexSignature(signature) => format!(
                "index_signature({};{};{})",
                signature.readonly,
                type_key(&signature.parameter_type),
                type_key(&signature.type_node)
            ),
        })
        .collect::<Vec<_>>()
        .join(",")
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
