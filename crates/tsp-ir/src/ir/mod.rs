//! Strongly-typed, desugared Core IR data model.
//!
//! Input: values produced by the single lowering pass (`crate::lower`).
//! Output: an immutable [`CoreProgram`] consumed by every backend and by the
//! compile-time evaluator in the separate `tsp-macro` crate.
//!
//! The IR deliberately contains no surface-only constructs: `using`,
//! `for...of`, `match`, `do...while`, compound assignment, template literals,
//! and other syntax sugar are all lowered before this model is built.

use tsp_diagnostics::{DiagnosticBag, Span};
use tsp_sema::ty::TypeId;
use tsp_sema::{ModuleId, SymbolId};

/// Stable identity of a local slot within one [`CoreFunction`] or module init.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LocalId(pub u32);

/// Stable identity of a lowered function, method, constructor, or closure body.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FuncId(pub u32);

/// Stable identity of a lowered class.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClassId(pub u32);

/// Stable identity of a lowered enum.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EnumId(pub u32);

/// Stable identity of a lowered module-level global.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GlobalId(pub u32);

/// Stable identity of one loop, used to resolve labeled `break` / `continue`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LoopId(pub u32);

/// Synthetic enum identity used for the built-in iterator protocol result.
///
/// `Variant 0` is `Yield(value)` and variant `1` is `Done(value)`, matching
/// `std/collections`' `IteratorResult<T, R>` without generating declaration
/// code for the embedded standard library.
pub const ITERATOR_RESULT_ENUM: EnumId = EnumId(u32::MAX);

/// Synthetic enum identity used for the standard-library `JsonValue` tagged
/// enum declared in `std/encoding`.
///
/// Declaration modules emit no Core enums, so the handle is reserved here.
/// Variant order matches the declaration: `Null`, `Boolean`, `Number`,
/// `String`, `Array`, and `Object`.
pub const JSON_VALUE_ENUM: EnumId = EnumId(u32::MAX - 1);

/// Synthetic enum identity for the standard-library `Ordering` constant enum
/// declared in `std/operator`.
pub const ORDERING_ENUM: EnumId = EnumId(u32::MAX - 2);

/// Synthetic enum identity for the standard-library `Month` constant enum
/// declared in `std/time`.
pub const MONTH_ENUM: EnumId = EnumId(u32::MAX - 3);

/// Synthetic enum identity for the standard-library `Weekday` constant enum
/// declared in `std/time`.
pub const WEEKDAY_ENUM: EnumId = EnumId(u32::MAX - 4);

/// Synthetic enum identity for `Base64.Alphabet` declared in `std/encoding`.
pub const BASE64_ALPHABET_ENUM: EnumId = EnumId(u32::MAX - 5);

/// Synthetic enum identity for `TextEncoding` declared in `std/encoding`.
pub const TEXT_ENCODING_ENUM: EnumId = EnumId(u32::MAX - 6);

/// Synthetic enum identity for `Promise.SettledResult`.
pub const PROMISE_SETTLED_RESULT_ENUM: EnumId = EnumId(u32::MAX - 7);

/// Synthetic enum identity for `SettleMode`.
pub const SETTLE_MODE_ENUM: EnumId = EnumId(u32::MAX - 8);

/// Internal sentinel used to carry a raw macro quote argument through Core IR.
#[doc(hidden)]
pub const RAW_START: char = '\u{E000}';

/// Internal sentinel used to terminate a raw macro quote argument in Core IR.
#[doc(hidden)]
pub const RAW_END: char = '\u{E001}';

/// A complete lowered program ready for any backend or the compile-time evaluator.
#[derive(Clone, Debug)]
pub struct CoreProgram {
    /// Module that owns program entry semantics.
    pub entry: ModuleId,
    /// Lowered user modules (standard-library declaration modules are skipped).
    pub modules: Vec<CoreModule>,
    /// Every function, method, constructor, and synthetic closure body.
    pub functions: Vec<CoreFunction>,
    /// Every user class, with interface default methods materialized.
    pub classes: Vec<CoreClass>,
    /// Every user enum (constant or tagged).
    pub enums: Vec<CoreEnum>,
    /// Every module-level global variable.
    pub globals: Vec<CoreGlobal>,
    /// Diagnostics collected while lowering.
    pub diagnostics: DiagnosticBag,
}

impl CoreProgram {
    /// Builds the backend-facing ordering and fact plan for this program.
    ///
    /// The plan is intentionally owned by the IR crate so every runtime
    /// backend observes the same module/class ordering, initializer recovery,
    /// and closure/local facts.
    pub fn backend_plan(&self) -> BackendPlan {
        BackendPlan::build(self)
    }

    /// Finds a lowered module by its semantic module identity.
    pub fn module(&self, id: ModuleId) -> Option<&CoreModule> {
        self.modules.iter().find(|module| module.id == id)
    }

    /// Finds a lowered module by its source path.
    pub fn module_by_path(&self, path: &str) -> Option<&CoreModule> {
        self.modules.iter().find(|module| module.path == path)
    }

    /// Finds a function by its handle.
    pub fn function(&self, id: FuncId) -> Option<&CoreFunction> {
        self.functions
            .get(id.0 as usize)
            .filter(|func| func.id == id)
    }

    /// Finds a class by its handle.
    pub fn class(&self, id: ClassId) -> Option<&CoreClass> {
        self.classes
            .get(id.0 as usize)
            .filter(|class| class.id == id)
    }

    /// Finds an enum by its handle.
    pub fn enumeration(&self, id: EnumId) -> Option<&CoreEnum> {
        self.enums.get(id.0 as usize).filter(|item| item.id == id)
    }

    /// Finds a global by its handle.
    pub fn global(&self, id: GlobalId) -> Option<&CoreGlobal> {
        self.globals
            .get(id.0 as usize)
            .filter(|global| global.id == id)
    }

    /// Returns the function whose declared name or mangled name matches
    /// `name`; exact mangled matches win over plain source names.
    pub fn find_function_by_name(&self, name: &str) -> Option<FuncId> {
        self.functions
            .iter()
            .find(|func| func.mangled_name == name)
            .or_else(|| self.functions.iter().find(|func| func.name == name))
            .map(|func| func.id)
    }
}

/// One lowered import edge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreImport {
    /// Source specifier as written in TSP.
    pub source: String,
    /// Resolved module identity when the module graph contains it.
    pub module: Option<ModuleId>,
    /// Imported binding names (empty for namespace or side-effect imports).
    pub names: Vec<String>,
    /// Whether every specifier was type-only.
    pub is_type_only: bool,
}

/// One lowered export entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreExport {
    /// Exported name, or `"default"`.
    pub name: String,
    /// Whether the export exists only in type space.
    pub is_type_only: bool,
    /// Backing symbol when one exists.
    pub symbol: Option<SymbolId>,
}

/// One lowered source module.
#[derive(Clone, Debug)]
pub struct CoreModule {
    /// Semantic module identity.
    pub id: ModuleId,
    /// Source path (or memory file name).
    pub path: String,
    /// Whether this module came from the embedded standard library.
    pub is_stdlib: bool,
    /// Lowered static imports.
    pub imports: Vec<CoreImport>,
    /// Lowered exports.
    pub exports: Vec<CoreExport>,
    /// Top-level executable initialization statements.
    pub init_stmts: Vec<CoreStmt>,
    /// Functions declared by this module.
    pub functions: Vec<FuncId>,
    /// Classes declared by this module.
    pub classes: Vec<ClassId>,
    /// Enums declared by this module.
    pub enums: Vec<EnumId>,
    /// Globals declared by this module.
    pub globals: Vec<GlobalId>,
}

/// One parameter of a lowered function.
#[derive(Clone, Debug)]
pub struct CoreParam {
    /// Local slot receiving the argument.
    pub local: LocalId,
    /// Source-level parameter name (synthetic for destructuring patterns).
    pub name: String,
    /// Parameter type.
    pub ty: TypeId,
    /// Whether the argument can be omitted without a default.
    pub is_optional: bool,
    /// Whether this is a rest parameter collecting remaining arguments.
    pub is_rest: bool,
    /// Optional default expression evaluated when the argument is absent.
    pub default: Option<CoreExpr>,
}

/// One captured outer binding of a closure body.
#[derive(Clone, Debug)]
pub struct CoreCapture {
    /// Local slot inside the closure function receiving the captured value.
    pub local: LocalId,
    /// Original binding name.
    pub name: String,
    /// Captured binding type.
    pub ty: TypeId,
    /// Whether the captured binding is mutable.
    pub mutable: bool,
}

/// One lowered function, method, constructor, or closure body.
#[derive(Clone, Debug)]
pub struct CoreFunction {
    /// Stable function handle.
    pub id: FuncId,
    /// Semantic symbol of a declared function, when one exists.
    pub symbol: Option<SymbolId>,
    /// Source-level function name.
    pub name: String,
    /// Unique backend-safe name (`format$0`, `Vec2.add$0`, ...).
    pub mangled_name: String,
    /// Whether the function is `async`.
    pub is_async: bool,
    /// Whether the function is a generator.
    pub is_generator: bool,
    /// Whether this function participates in the algebraic-effect state
    /// machine protocol. Pure functions keep `effectful == false` and are
    /// emitted exactly as before.
    pub effectful: bool,
    /// Whether the function is a compile-time macro body.
    ///
    /// Macro functions execute only inside the compile-time evaluator and are
    /// never emitted by runtime backends.
    pub is_macro: bool,
    /// Ordered formal parameters.
    pub params: Vec<CoreParam>,
    /// Exact capabilities received through the separate, ordered capability
    /// channel. They are never counted as source parameters.
    pub capabilities: Vec<CoreCapability>,
    /// Lexical captures supplied when a closure is constructed.
    pub captures: Vec<CoreCapture>,
    /// If present, the closure also captures the enclosing receiver.
    pub lexical_receiver: Option<CoreLexicalReceiver>,
    /// Whether the constructor body explicitly invokes `super`.
    pub calls_super: bool,
    /// Desugared body statements.
    pub body: Vec<CoreStmt>,
    /// Declared or inferred return type.
    pub return_type: TypeId,
    /// Source span of the declaration or expression.
    pub span: Span,
}

/// Class context captured by an arrow or trailing closure that uses `this` or `super`.
#[derive(Clone, Copy, Debug)]
pub struct CoreLexicalReceiver {
    /// Lexical class, used to resolve `super` independently of the dynamic receiver.
    pub class: ClassId,
    /// Whether the captured receiver is a class object rather than an instance.
    pub is_static: bool,
}

/// One lowered class field.
#[derive(Clone, Debug)]
pub struct CoreField {
    /// Field name.
    pub name: String,
    /// Declared field type.
    pub ty: TypeId,
    /// Whether the field belongs to the constructor object (static).
    pub is_static: bool,
    /// Whether the field is read-only.
    pub is_readonly: bool,
    /// Optional default initializer.
    pub default: Option<CoreExpr>,
    /// Capability copied from the constructor channel into this field.
    pub injected: Option<CoreCapability>,
}

/// One lowered method entry on a class.
#[derive(Clone, Debug)]
pub struct CoreMethod {
    /// Function body implementing the method.
    pub func: FuncId,
    /// Source-level method name.
    pub name: String,
    /// Canonical runtime dispatch name. This differs from `name` only for
    /// overloaded virtual slots.
    pub dispatch_name: String,
    /// Whether the method is static.
    pub is_static: bool,
    /// Whether the method is abstract (has no executable body).
    pub is_abstract: bool,
    /// Coarse runtime argument categories used by the evaluator to select
    /// among source-level overloads. Empty means legacy arity-only dispatch.
    pub dispatch: Vec<DispatchType>,
}

/// An inherited or interface slot exposed by a concrete implementation.
#[derive(Clone, Debug)]
pub struct CoreMethodAlias {
    /// Runtime key used by calls through the base class or interface.
    pub slot: String,
    /// Class that owns the lowered implementation.
    pub owner: ClassId,
    /// Runtime key of the implementation on its declaring class.
    pub implementation: String,
    /// Lowered body of the implementation.
    pub func: FuncId,
    /// Whether the method is on the constructor object.
    pub is_static: bool,
}

/// Runtime categories sufficient to distinguish ordinary source overloads.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DispatchType {
    Any,
    Int,
    Float,
    String,
    Boolean,
    Nullish,
    Class(ClassId),
    Interface(SymbolId),
    Enum(EnumId),
    Union(Vec<Self>),
    Intersection(Vec<Self>),
}

/// One lowered class declaration.
#[derive(Clone, Debug)]
pub struct CoreClass {
    /// Stable class handle.
    pub id: ClassId,
    /// Semantic symbol of the class.
    pub symbol: SymbolId,
    /// Source-level class name.
    pub name: String,
    /// Immediate base class, if any.
    pub base: Option<ClassId>,
    /// Name of a built-in runtime base class (for example `Error`) that is
    /// not lowered to a `CoreClass` of its own.
    pub builtin_base: Option<String>,
    /// Implemented interface symbols in declaration order.
    pub interfaces: Vec<SymbolId>,
    /// Instance and static fields.
    pub fields: Vec<CoreField>,
    /// Explicit constructors in declaration order.
    pub constructors: Vec<FuncId>,
    /// Methods declared directly on the class.
    pub methods: Vec<CoreMethod>,
    /// Default methods inherited from interfaces and materialized onto this
    /// concrete class so backends never need to traverse the interface graph.
    pub default_methods: Vec<CoreMethod>,
    /// Additional dispatch slots satisfied by the methods of this class.
    pub method_aliases: Vec<CoreMethodAlias>,
    /// Static initialization blocks in declaration order.
    pub static_blocks: Vec<Vec<CoreStmt>>,
}

/// One lowered enum variant.
#[derive(Clone, Debug)]
pub struct CoreEnumVariant {
    /// Variant name.
    pub name: String,
    /// Compile-time constant value of a constant enum member.
    pub const_value: Option<CoreConst>,
    /// Number of payload values for a tagged enum variant.
    pub payload_len: usize,
}

/// One lowered enum declaration.
#[derive(Clone, Debug)]
pub struct CoreEnum {
    /// Stable enum handle.
    pub id: EnumId,
    /// Semantic symbol of the enum.
    pub symbol: SymbolId,
    /// Source-level enum name.
    pub name: String,
    /// Whether this enum carries variant payloads.
    pub is_tagged: bool,
    /// Ordered variants.
    pub variants: Vec<CoreEnumVariant>,
}

/// One lowered module-level global.
#[derive(Clone, Debug)]
pub struct CoreGlobal {
    /// Stable global handle.
    pub id: GlobalId,
    /// Semantic symbol of the binding.
    pub symbol: SymbolId,
    /// Owning module.
    pub module: ModuleId,
    /// Source-level binding name.
    pub name: String,
    /// Whether assignments to the global are allowed.
    pub mutable: bool,
    /// Declared or inferred value type.
    pub ty: TypeId,
    /// Optional initializer expression.
    pub init: Option<CoreExpr>,
}

/// Assignment target of [`CoreStmt::Assign`].
mod expr;
mod plan;
mod stmt;

pub use expr::*;
pub use plan::*;
pub use stmt::*;
