//! Macros: model.

use super::*;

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
pub(super) struct LoadedModule {
    pub(super) specifier: String,
    pub(super) path: Option<PathBuf>,
    pub(super) source: String,
    pub(super) source_file: SourceFile,
    pub(super) resolved_imports: HashMap<String, usize>,
    pub(super) report_load_errors: bool,
}

#[derive(Debug, Clone)]
pub(super) struct StaticModuleEdge {
    pub(super) specifier: String,
    pub(super) span: Span,
}

#[derive(Debug, Clone)]
pub struct MacroExpansion {
    pub source_file: SourceFile,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct MacroReference {
    pub(super) module: usize,
    pub(super) name: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ImportBinding {
    Builtin(BuiltinFunction),
    AstFactoryMethod(&'static str),
    StdEnum(&'static str),
    PreludeClass(&'static str),
    Macro(MacroReference),
    Function(MacroReference),
    Class(MacroReference),
    Enum(MacroReference),
    BuiltinNamespace(&'static str),
    Namespace(usize),
    StdNamespace(&'static str),
    StdClass(&'static str),
    StdFunction(&'static str),
    Unknown,
}

pub(super) const AST_ABSTRACT_FACTORY_NAMES: &[&str] = &[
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

pub(super) const AST_ENUM_NAMES: &[&str] = &[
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

pub(super) fn ast_factory_name(name: &str) -> Option<&'static str> {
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
pub(super) enum BuiltinFunction {
    AstFactory(&'static str),
    UseMacroContext,
    ConsoleInfo,
    ConsoleWarn,
    ConsoleError,
    ProcessGetCurrentProcess,
}

impl BuiltinFunction {
    pub(super) fn from_ast_name(name: &str) -> Option<Self> {
        match name {
            "useMacroContext" => Some(Self::UseMacroContext),
            _ => ast_factory_name(name).map(Self::AstFactory),
        }
    }

    pub(super) fn from_opaque_name(text: &str) -> Option<Self> {
        match text {
            "builtin:UseMacroContext" => Some(Self::UseMacroContext),
            "builtin:ConsoleInfo" => Some(Self::ConsoleInfo),
            "builtin:ConsoleWarn" => Some(Self::ConsoleWarn),
            "builtin:ConsoleError" => Some(Self::ConsoleError),
            "builtin:ProcessGetCurrentProcess" => Some(Self::ProcessGetCurrentProcess),
            _ => text
                .strip_prefix("astfactory:")
                .and_then(ast_factory_name)
                .map(Self::AstFactory),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct ModuleInfo {
    pub(super) specifier: String,
    pub(super) path: Option<PathBuf>,
    pub(super) source: String,
    pub(super) source_file: SourceFile,
    pub(super) macros: Vec<MacroDeclaration>,
    pub(super) macro_names: HashMap<String, usize>,
    pub(super) functions: Vec<FunctionDeclaration>,
    pub(super) function_names: HashMap<String, usize>,
    pub(super) classes: Vec<ClassDeclaration>,
    pub(super) class_names: HashMap<String, usize>,
    pub(super) enums: Vec<EnumDeclaration>,
    pub(super) enum_names: HashMap<String, usize>,
    pub(super) value_bindings: HashSet<String>,
    pub(super) types: CastBindings,
    pub(super) resolved_imports: HashMap<String, usize>,
    pub(super) exports: HashMap<String, ImportBinding>,
    pub(super) imports: HashMap<String, ImportBinding>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct MacroTypeBindings {
    pub(super) named: HashMap<String, Option<&'static str>>,
    pub(super) aliases: HashMap<String, TypeAliasDeclaration>,
    pub(super) namespaces: HashMap<String, String>,
    pub(super) reexports: HashMap<String, std::rc::Rc<HashMap<String, EvaluatorTypeOrigin>>>,
    pub(super) imported: HashMap<String, EvaluatorTypeOrigin>,
    pub(super) declarations: HashMap<Span, String>,
}

pub(crate) enum MacroTypeBinding<'a> {
    External(usize, Span),
    Standard(&'static str),
    Alias(&'a str, &'a TypeAliasDeclaration),
}

#[derive(Debug)]
pub(crate) struct World {
    pub(super) modules: Vec<ModuleInfo>,
    pub(super) class_cache:
        std::cell::RefCell<HashMap<MacroReference, std::rc::Rc<MacroClassData>>>,
    pub(super) enum_cache: std::cell::RefCell<HashMap<MacroReference, std::rc::Rc<MacroEnumData>>>,
}

impl World {
    pub(super) fn quote_definition_module(
        &self,
        origin: &QuoteOrigin,
        caller: usize,
    ) -> Option<usize> {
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
    pub(super) container: String,
    /// Name of the array property inside the owner.
    pub(super) property: String,
    /// The mutated array.
    pub(super) array: EvalArray<MacroValue>,
}

#[derive(Debug, Clone)]
pub(crate) struct MacroDiagnostic {
    pub(super) message: Utf16String,
    pub(super) code: Option<Utf16String>,
    pub(super) severity: u8,
    pub(super) node: Option<MacroNode>,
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
    UInt(u64),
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
    Promise(PromiseHandle),
    Date(MacroDate),
    NativeObject(MacroNativeObject),
    Opaque(String),
    Closure(std::rc::Rc<MacroClosure>),
    Class(std::rc::Rc<MacroClassData>),
    Instance(std::rc::Rc<std::cell::RefCell<MacroInstance>>),
    Enum(std::rc::Rc<MacroEnumData>),
    EnumValue(std::rc::Rc<MacroEnumValue>),
    Error(std::rc::Rc<std::cell::RefCell<MacroErrorValue>>),
    RegExp(std::rc::Rc<std::cell::RefCell<super::regex::MacroRegExp>>),
    RegExpMatch(std::rc::Rc<super::regex::MacroRegExpMatch>),
    Process,
    Map(std::rc::Rc<std::cell::RefCell<Vec<(MacroValue, MacroValue)>>>),
    Set(std::rc::Rc<std::cell::RefCell<Vec<MacroValue>>>),
    Iterator(std::rc::Rc<std::cell::RefCell<MacroIterator>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MacroDate {
    pub(super) timestamp: i64,
    pub(super) offset_minutes: i64,
}

pub(crate) type PromiseHandle = std::rc::Rc<std::cell::RefCell<MacroPromise>>;

#[derive(Debug)]
pub(crate) struct MacroPromise {
    pub(super) outcome: Option<MacroPromiseOutcome>,
    pub(super) locked: bool,
    pub(super) reactions: Vec<PromiseReaction>,
    pub(super) dependents: Vec<PromiseHandle>,
}

#[derive(Debug, Clone)]
pub(crate) enum MacroPromiseOutcome {
    Fulfilled(MacroValue),
    Rejected(MacroValue),
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub(crate) enum PromiseReaction {
    Then {
        on_fulfilled: Option<MacroValue>,
        on_rejected: Option<MacroValue>,
        result: PromiseHandle,
    },
    Finally {
        on_finally: Option<MacroValue>,
        result: PromiseHandle,
    },
    FinallyAfterCleanup {
        original: MacroPromiseOutcome,
        result: PromiseHandle,
    },
    AggregateAll {
        state: std::rc::Rc<std::cell::RefCell<AggregateState>>,
        index: usize,
        all_settled: bool,
    },
    AggregateAny {
        state: std::rc::Rc<std::cell::RefCell<AggregateState>>,
    },
    AggregateRace {
        state: std::rc::Rc<std::cell::RefCell<AggregateState>>,
    },
}

#[derive(Debug)]
pub(crate) struct AggregateState {
    pub(super) result: PromiseHandle,
    pub(super) results: Vec<MacroValue>,
    pub(super) remaining: usize,
    pub(super) done: bool,
}

pub(crate) type AbortSignalHandle = std::rc::Rc<std::cell::RefCell<MacroAbortSignal>>;

#[derive(Debug)]
pub(crate) struct MacroAbortSignal {
    pub(super) aborted: bool,
    pub(super) reason: Option<MacroValue>,
    pub(super) listeners: Vec<(u64, MacroValue)>,
    pub(super) next_listener_id: u64,
    pub(super) waiters: Vec<PromiseHandle>,
    pub(super) dependents: Vec<AbortSignalHandle>,
    pub(super) timeout_due: Option<i64>,
}

#[derive(Debug)]
pub(crate) struct MacroTimer {
    pub(super) delay: i64,
    pub(super) active: bool,
    pub(super) callback: Option<MacroValue>,
}

#[derive(Debug)]
pub(crate) struct MacroDisposable {
    pub(super) active: bool,
    pub(super) signal: Option<AbortSignalHandle>,
    pub(super) listener_id: u64,
}

#[derive(Debug)]
pub(crate) struct MacroInterval {
    pub(super) delay: i64,
    pub(super) active: bool,
    pub(super) signal: Option<AbortSignalHandle>,
    pub(super) next_tick: i64,
}

#[derive(Debug)]
pub(crate) enum MacroScheduledTimer {
    Callback {
        timer: std::rc::Rc<std::cell::RefCell<MacroTimer>>,
        callback: MacroValue,
    },
    AbortSignal {
        signal: AbortSignalHandle,
        reason: MacroValue,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum MacroNativeObject {
    AbortSignal(AbortSignalHandle),
    AbortController(AbortSignalHandle),
    Timer(std::rc::Rc<std::cell::RefCell<MacroTimer>>),
    Disposable(std::rc::Rc<std::cell::RefCell<MacroDisposable>>),
    Interval(std::rc::Rc<std::cell::RefCell<MacroInterval>>),
}

impl MacroNativeObject {
    pub(super) fn type_name(&self) -> &'static str {
        match self {
            Self::AbortSignal(_) => "AbortSignal",
            Self::AbortController(_) => "AbortController",
            Self::Timer(_) => "Timer",
            Self::Disposable(_) => "Disposable",
            Self::Interval(_) => "Iterator",
        }
    }

    pub(super) fn display_name(&self) -> &'static str {
        match self {
            Self::AbortSignal(_) => "AbortSignal",
            Self::AbortController(_) => "AbortController",
            Self::Timer(_) => "Timer",
            Self::Disposable(_) => "Disposable",
            Self::Interval(_) => "Interval",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct MacroIterator {
    pub(super) kind: MacroIteratorKind,
    pub(super) done: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum MacroIteratorKind {
    Values {
        values: Vec<MacroValue>,
        index: usize,
    },
    Array {
        array: EvalArray<MacroValue>,
        index: usize,
        mode: ArrayIterMode,
    },
    Map {
        map: std::rc::Rc<std::cell::RefCell<Vec<(MacroValue, MacroValue)>>>,
        index: usize,
        mode: MapIterMode,
    },
    Set {
        set: std::rc::Rc<std::cell::RefCell<Vec<MacroValue>>>,
        index: usize,
        mode: SetIterMode,
    },
    Concat {
        sources: Vec<MacroValue>,
        index: usize,
        current: Option<std::rc::Rc<std::cell::RefCell<MacroIterator>>>,
    },
    MapLazy {
        inner: std::rc::Rc<std::cell::RefCell<MacroIterator>>,
        mapper: MacroCallable,
        index: i64,
    },
    FilterLazy {
        inner: std::rc::Rc<std::cell::RefCell<MacroIterator>>,
        predicate: MacroCallable,
        index: i64,
    },
    FlatMapLazy {
        inner: std::rc::Rc<std::cell::RefCell<MacroIterator>>,
        mapper: MacroCallable,
        index: i64,
        current: Option<std::rc::Rc<std::cell::RefCell<MacroIterator>>>,
    },
    TakeLazy {
        inner: std::rc::Rc<std::cell::RefCell<MacroIterator>>,
        remaining: usize,
    },
    DropLazy {
        inner: std::rc::Rc<std::cell::RefCell<MacroIterator>>,
        remaining: usize,
    },
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArrayIterMode {
    Values,
    Keys,
    Entries,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MapIterMode {
    Entries,
    Keys,
    Values,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SetIterMode {
    Values,
    Entries,
}

#[derive(Debug, Clone)]
pub(crate) enum MacroCallable {
    Closure(std::rc::Rc<MacroClosure>),
    Function(MacroReference),
}

pub(super) type MacroBinding = std::rc::Rc<std::cell::RefCell<Option<MacroValue>>>;

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub(crate) enum MacroClosureBody {
    Block(BlockStatement),
    Expression(Box<Expression>),
    EnumConstructor {
        data: std::rc::Rc<MacroEnumData>,
        member: String,
    },
    Native(NativeClosure),
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub(crate) enum NativeClosure {
    PromiseResolve(std::rc::Weak<std::cell::RefCell<MacroPromise>>),
    PromiseReject(std::rc::Weak<std::cell::RefCell<MacroPromise>>),
    RejectWith(std::rc::Weak<std::cell::RefCell<MacroPromise>>, MacroValue),
}

#[derive(Debug)]
pub(crate) struct MacroClosure {
    pub(super) module: usize,
    pub(super) type_parameters: HashSet<String>,
    pub(super) parameters: Vec<Parameter>,
    pub(super) body: MacroClosureBody,
    pub(super) captured: Vec<HashMap<String, MacroBinding>>,
    pub(super) this_value: Option<MacroValue>,
    pub(super) super_value: Option<std::rc::Rc<MacroClassData>>,
    pub(super) is_async: bool,
    pub(super) name: Option<String>,
}

#[derive(Debug)]
pub(crate) struct MacroClassData {
    pub(super) module: usize,
    pub(super) name: String,
    pub(super) declaration: ClassDeclaration,
    pub(super) captured: Vec<HashMap<String, MacroBinding>>,
    pub(super) type_parameters: HashSet<String>,
    pub(super) statics: std::cell::RefCell<HashMap<String, MacroValue>>,
    pub(super) base: std::cell::RefCell<Option<std::rc::Rc<MacroClassData>>>,
    pub(super) static_state: std::cell::Cell<u8>,
}

impl MacroClassData {
    pub(super) fn is_same_or_derived_from_name(&self, name: &str) -> bool {
        if self.name == name {
            return true;
        }
        let mut current = self.base.borrow().clone();
        let mut guard = 0;
        while let Some(base) = current {
            if base.name == name {
                return true;
            }
            guard += 1;
            if guard > 64 {
                break;
            }
            current = base.base.borrow().clone();
        }
        false
    }
}

#[derive(Debug)]
pub(crate) struct MacroInstance {
    pub(super) class: std::rc::Rc<MacroClassData>,
    pub(super) fields: HashMap<String, MacroValue>,
}

#[derive(Debug)]
pub(crate) struct MacroEnumData {
    pub(super) module: usize,
    pub(super) name: String,
    pub(super) declaration: EnumDeclaration,
    pub(super) captured: Vec<HashMap<String, MacroBinding>>,
    pub(super) values: std::cell::RefCell<HashMap<String, MacroValue>>,
    pub(super) is_tagged: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct MacroEnumValue {
    pub(super) enum_name: String,
    pub(super) member: String,
    pub(super) fields: Vec<(String, MacroValue)>,
}

#[derive(Debug, Clone)]
pub(crate) struct MacroErrorValue {
    pub(super) name: String,
    pub(super) message: String,
    pub(super) cause: Option<MacroValue>,
    pub(super) stack: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct SemanticTypeValue {
    pub(super) kind: &'static str,
    pub(super) display: String,
    pub(super) data: std::rc::Rc<std::cell::RefCell<SemanticTypeData>>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SemanticTypeData {
    pub(super) name: Option<String>,
    pub(super) value: Option<MacroValue>,
    pub(super) declaration: Option<MacroNode>,
    pub(super) type_arguments: Vec<std::rc::Rc<SemanticTypeValue>>,
    pub(super) members: Vec<SemanticMember>,
    pub(super) base: Option<std::rc::Rc<SemanticTypeValue>>,
    pub(super) interfaces: Vec<std::rc::Rc<SemanticTypeValue>>,
    pub(super) is_async: bool,
    pub(super) parameters: Vec<std::rc::Rc<SemanticTypeValue>>,
    pub(super) return_type: Option<std::rc::Rc<SemanticTypeValue>>,
    pub(super) is_tagged: bool,
    pub(super) is_readonly: bool,
    pub(super) elements: Vec<std::rc::Rc<SemanticTypeValue>>,
    pub(super) constraint: Option<std::rc::Rc<SemanticTypeValue>>,
    pub(super) is_static: bool,
    pub(super) is_readonly_member: bool,
    pub(super) is_optional: bool,
    pub(super) is_method: bool,
    pub(super) access: u8,
    pub(super) canonical: Option<SemanticCanonical>,
    pub(super) hierarchy: std::rc::Rc<HashMap<String, Vec<String>>>,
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
    pub(super) name: String,
    pub(super) ty: std::rc::Rc<SemanticTypeValue>,
    pub(super) is_static: bool,
    pub(super) is_readonly: bool,
    pub(super) is_optional: bool,
    pub(super) is_method: bool,
    pub(super) access: u8,
    pub(super) declaration: Option<MacroNode>,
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
                    | Self::Date(_)
                    | Self::NativeObject(_)
                    | Self::Closure(_)
                    | Self::Class(_)
                    | Self::Instance(_)
                    | Self::Enum(_)
                    | Self::EnumValue(_)
                    | Self::Error(_)
                    | Self::RegExp(_)
                    | Self::RegExpMatch(_)
                    | Self::Process
                    | Self::Map(_)
                    | Self::Set(_)
                    | Self::Iterator(_)
            ),
            "Map" | "ReadonlyMap" => matches!(self, Self::Map(_)),
            "Set" | "ReadonlySet" => matches!(self, Self::Set(_)),
            "Iterator" | "Iterator.Object" | "Iterable" => matches!(self, Self::Iterator(_)),
            "Int" => matches!(self, Self::Int(_) | Self::UInt(_)),
            "Float" | "String" | "Boolean" => self.type_description() == name,
            "Type" => matches!(self, Self::SemanticObject(_)),
            "Promise" => matches!(self, Self::Promise(_)),
            "Date" => matches!(self, Self::Date(_)),
            "AbortSignal" => {
                matches!(self, Self::NativeObject(MacroNativeObject::AbortSignal(_)))
            }
            "AbortController" => {
                matches!(
                    self,
                    Self::NativeObject(MacroNativeObject::AbortController(_))
                )
            }
            "Timer" => matches!(self, Self::NativeObject(MacroNativeObject::Timer(_))),
            "Function" => matches!(self, Self::Closure(_)),
            "Error" => matches!(self, Self::Error(_)),
            "RegExp" => matches!(self, Self::RegExp(_)),
            "RegExp.Match" => matches!(self, Self::RegExpMatch(_)),
            "Process" => matches!(self, Self::Process),
            name if is_ast_type_name(name) => match self {
                Self::Node(node) => node_matches_type_name(node, name),
                Self::SemanticObject(value) => semantic_matches_type_name(value, name),
                _ => self.type_description() == name,
            },
            _ => match self {
                Self::Instance(instance) => {
                    instance.borrow().class.is_same_or_derived_from_name(name)
                }
                Self::Class(class) => class.name == name,
                Self::EnumValue(value) => value.enum_name == name,
                _ => return None,
            },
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

    pub(super) fn from_utf16_string(value: Utf16String) -> Self {
        match value.to_utf8() {
            Ok(text) => Self::String(text),
            Err(_) => Self::UnpairedString(value),
        }
    }

    pub(super) fn string_units(&self) -> Option<impl Iterator<Item = u16> + Clone + '_> {
        let (text, units): (&str, &[u16]) = match self {
            Self::String(text) => (text, &[]),
            Self::UnpairedString(value) => ("", value.units()),
            _ => return None,
        };
        Some(text.encode_utf16().chain(units.iter().copied()))
    }

    pub(super) fn type_description(&self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Void => "void",
            Self::Null => "null",
            Self::Boolean(_) => "Boolean",
            Self::Int(_) => "Int",
            Self::UInt(_) => "UInt",
            Self::Float(_) => "Float",
            Self::String(_) | Self::UnpairedString(_) => "String",
            Self::PreludeClass(_) | Self::Class(_) => "Class",
            Self::Array(_) => "Array",
            Self::Node(node) => node.kind_name(),
            Self::Context => "MacroContext",
            Self::SourceFile(_) => "SourceFile",
            Self::TypeChecker(_) => "TypeChecker",
            Self::Diagnostic(_) => "Diagnostic",
            Self::SemanticObject(_) => "Type",
            Self::Promise(_) => "Promise",
            Self::Date(_) => "Date",
            Self::NativeObject(object) => object.type_name(),
            Self::Opaque(_) => "opaque compiler value",
            Self::Closure(_) => "Function",
            Self::Instance(_) => "Object",
            Self::Enum(_) => "Enum",
            Self::EnumValue(_) => "Object",
            Self::Error(_) => "Error",
            Self::RegExp(_) => "RegExp",
            Self::RegExpMatch(_) => "RegExpMatch",
            Self::Process => "Process",
            Self::Map(_) => "Map",
            Self::Set(_) => "Set",
            Self::Iterator(_) => "Iterator",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct MacroError {
    pub(super) span: Span,
    pub(super) code: &'static str,
    pub(super) message: String,
    pub(super) flow: Option<Box<Flow>>,
    pub(super) throw_value: Option<Box<MacroValue>>,
}

impl MacroError {
    pub(super) fn new(span: Span, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            span,
            code,
            message: message.into(),
            flow: None,
            throw_value: None,
        }
    }

    pub(super) fn diagnostic(self) -> Diagnostic {
        Diagnostic::error_with_code(self.span, self.code, self.message)
    }
}

pub(crate) type MacroResult<T> = Result<T, MacroError>;

#[derive(Debug)]
pub(crate) struct ExpansionState {
    pub(super) array_writes: crate::evaluation::ArrayWrites<MacroValue>,
    pub(super) diagnostics: Vec<Diagnostic>,
    pub(super) steps: usize,
    pub(super) next_hygiene_id: usize,
    pub(super) quote_modules: BTreeSet<QuoteModule>,
    pub(super) array_mutations: std::rc::Rc<std::cell::RefCell<Vec<ArrayMutation>>>,
    pub(super) target: crate::CompilationTarget,
    pub(super) virtual_clock: i64,
    pub(super) scheduled_timers: Vec<(i64, MacroScheduledTimer)>,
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
            virtual_clock: 0,
            scheduled_timers: Vec::new(),
        }
    }

    pub(crate) fn tick(&mut self, span: Span) -> MacroResult<()> {
        self.charge(span, 1)
    }

    pub(super) fn charge(&mut self, span: Span, steps: usize) -> MacroResult<()> {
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
